#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

//! Dev Process Radar application entrypoint.

mod cli;
mod collector_loop;
mod fonts;
mod icon;
mod png_writer;
mod sw_renderer;
mod tray;

#[cfg(target_os = "windows")]
mod win32_host;

/// Render a deterministic headless PNG screenshot via the pure-CPU `SoftwareRenderer`
/// (works on both Windows and headless Linux CI containers without X11/Wayland/GPU).
pub(crate) fn render_headless_screenshot(cli: &cli::CliOptions) {
    let Some(path) = cli.screenshot_path.as_ref() else {
        return;
    };

    const WIDTH: usize = 1280;
    const HEIGHT: usize = 820;

    let mut backend = if cli.use_demo_backend() {
        collector_loop::CollectorBackend::demo(cli.wsl_stopped)
    } else {
        collector_loop::CollectorBackend::native(cli.interval_ms)
    };
    let snapshot = backend.collect_snapshot();
    let initial_icons = backend.extract_new_icons(&snapshot, collector_loop::MAX_ICONS_PER_TICK);
    backend.shutdown();

    let ctx = egui::Context::default();
    let _loaded = fonts::install_system_fonts(&ctx);
    ctx.set_pixels_per_point(1.0);

    radar_ui::RadarUiState::apply_theme_mode(&ctx, cli.dark_mode);
    let mut ui_state = radar_ui::RadarUiState::new();
    for (key, icon) in initial_icons {
        ui_state.ingest_exe_icon(&ctx, key, icon.width, icon.height, &icon.rgba);
    }
    ui_state.set_tab(cli.initial_tab);
    ui_state.set_view_mode(cli.initial_view);
    ui_state.set_dark_mode(cli.dark_mode);
    ui_state.set_show_system(cli.show_system);
    ui_state.set_sidebar_open(!cli.sidebar_collapsed);
    ui_state.set_hotkey_label(cli.hotkey.map(|h| h.display_label()).unwrap_or_default());
    if let Some(query) = cli.query.as_ref() {
        ui_state.set_query(query.clone());
    }
    if cli.select_first && !ui_state.select_first_visible(&snapshot) {
        ui_state.request_select_first();
    }

    let mut renderer = sw_renderer::SoftwareRenderer::new();
    let mut rgba = vec![0u8; WIDTH * HEIGHT * 4];
    for frame_idx in 0..4 {
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(WIDTH as f32, HEIGHT as f32),
            )),
            time: Some(frame_idx as f64 * 0.016),
            focused: true,
            ..Default::default()
        };
        let full_output = ctx.run(raw_input, |ctx| {
            let _ = ui_state.show_frame(ctx, &snapshot);
        });
        renderer.update_textures(&full_output.textures_delta);
        if frame_idx == 3 {
            let primitives = ctx.tessellate(full_output.shapes, 1.0);
            let clear_rgba = ctx.style().visuals.panel_fill.to_array();
            renderer.render(
                &mut rgba,
                WIDTH,
                HEIGHT,
                1.0,
                clear_rgba,
                &primitives,
                sw_renderer::PixelFormat::Rgba,
            );
        }
    }

    let png_bytes = match png_writer::encode_rgba_png(WIDTH as u32, HEIGHT as u32, &rgba) {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!("radar-app: failed to encode screenshot: {err}");
            std::process::exit(1);
        }
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = std::fs::create_dir_all(parent) {
                eprintln!(
                    "radar-app: failed to create screenshot directory '{}': {err}",
                    parent.display()
                );
                std::process::exit(1);
            }
        }
    }
    if let Err(err) = std::fs::write(path, png_bytes) {
        eprintln!("radar-app: failed to write PNG to '{}': {err}", path.display());
        std::process::exit(1);
    }
}

#[cfg(target_os = "windows")]
fn main() {
    let cli = match cli::CliOptions::from_env() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("error: {error}\n\n{}", cli::CliOptions::usage_text());
            std::process::exit(2);
        }
    };
    if cli.help_requested {
        println!("{}", cli::CliOptions::usage_text());
        return;
    }
    win32_host::run(cli);
}

#[cfg(not(target_os = "windows"))]
mod preview {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use radar_core::{ActionRequest, SystemSnapshot};
    use radar_ui::RadarUiState;

    use crate::cli::CliOptions;
    use crate::collector_loop::{CollectorBackend, CollectorRuntime};

    const DEFAULT_WINDOW_WIDTH: f32 = 1240.0;
    const DEFAULT_WINDOW_HEIGHT: f32 = 780.0;
    const MIN_WINDOW_WIDTH: f32 = 880.0;
    const MIN_WINDOW_HEIGHT: f32 = 540.0;
    const SCREENSHOT_SETTLE_FRAMES: u32 = 4;
    const SCREENSHOT_MAX_FRAMES: u32 = 90;

    struct ScreenshotCapture {
        path: PathBuf,
        frames_rendered: u32,
        requested: bool,
        finished: bool,
        failed_flag: Arc<AtomicBool>,
    }

    struct RadarApp {
        ui_state: RadarUiState,
        snapshot: Arc<SystemSnapshot>,
        collector: CollectorRuntime,
        screenshot: Option<ScreenshotCapture>,
    }

    impl RadarApp {
        fn new(cc: &eframe::CreationContext<'_>, cli: CliOptions, failed: Arc<AtomicBool>) -> Self {
            let screenshot_mode = cli.screenshot_path.is_some();
            let mut backend = if cli.use_demo_backend() {
                CollectorBackend::demo(cli.wsl_stopped)
            } else {
                CollectorBackend::native(cli.interval_ms)
            };
            let initial_snapshot = Arc::new(backend.collect_snapshot());
            let repaint_ctx = cc.egui_ctx.clone();
            let collector = CollectorRuntime::spawn(
                backend,
                Duration::from_millis(cli.interval_ms),
                Arc::new(AtomicBool::new(true)),
                Arc::new(AtomicBool::new(screenshot_mode)),
                false,
                Arc::new(move || repaint_ctx.request_repaint()),
            );
            let _fonts = crate::fonts::install_system_fonts(&cc.egui_ctx);
            RadarUiState::apply_theme_mode(&cc.egui_ctx, cli.dark_mode);
            let mut ui_state = RadarUiState::new();
            ui_state.set_tab(cli.initial_tab);
            ui_state.set_view_mode(cli.initial_view);
            ui_state.set_dark_mode(cli.dark_mode);
            ui_state.set_show_system(cli.show_system);
            ui_state.set_sidebar_open(!cli.sidebar_collapsed);
            ui_state.set_hotkey_label(cli.hotkey.map(|h| h.display_label()).unwrap_or_default());
            if let Some(query) = cli.query {
                ui_state.set_query(query);
            }
            if cli.select_first && !ui_state.select_first_visible(&initial_snapshot) {
                ui_state.request_select_first();
            }
            Self {
                ui_state,
                snapshot: initial_snapshot,
                collector,
                screenshot: cli.screenshot_path.map(|path| ScreenshotCapture {
                    path,
                    frames_rendered: 0,
                    requested: false,
                    finished: false,
                    failed_flag: failed,
                }),
            }
        }

        fn dispatch(&mut self, ctx: &egui::Context, action: ActionRequest) {
            match action {
                ActionRequest::RefreshNow => self.collector.refresh_now(),
                ActionRequest::CopyText { text } => {
                    ctx.copy_text(text);
                    self.ui_state.push_toast(true, "已复制到剪贴板");
                }
                action => self.collector.execute_action(action),
            }
        }

        fn poll_screenshot(&mut self, ctx: &egui::Context) {
            let Some(capture) = self.screenshot.as_mut() else { return };
            if capture.finished { return; }
            let image = ctx.input(|input| input.events.iter().find_map(|event| match event {
                egui::Event::Screenshot { image, .. } => Some(Arc::clone(image)),
                _ => None,
            }));
            if let Some(image) = image {
                if let Err(error) = crate::png_writer::write_color_image_png(&capture.path, &image, true) {
                    eprintln!("radar-app: failed to save screenshot: {error}");
                    capture.failed_flag.store(true, Ordering::Release);
                }
                capture.finished = true;
                self.collector.shutdown();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            capture.frames_rendered += 1;
            if !capture.requested && capture.frames_rendered >= SCREENSHOT_SETTLE_FRAMES {
                capture.requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            } else if capture.frames_rendered >= SCREENSHOT_MAX_FRAMES {
                eprintln!("radar-app: timed out waiting for screenshot after {} frames", capture.frames_rendered);
                capture.failed_flag.store(true, Ordering::Release);
                capture.finished = true;
                self.collector.shutdown();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            ctx.request_repaint();
        }
    }

    impl eframe::App for RadarApp {
        fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            let drained = self.collector.drain_events();
            if let Some(snapshot) = drained.snapshot {
                self.snapshot = snapshot;
            }
            for outcome in drained.outcomes {
                self.ui_state.push_outcome(outcome);
            }
            for (key, icon) in drained.icons {
                self.ui_state
                    .ingest_exe_icon(ctx, key, icon.width, icon.height, &icon.rgba);
            }
            let output = self.ui_state.show_frame(ctx, &self.snapshot);
            self.collector.sync_paused(output.paused);
            if output.refresh_requested { self.collector.refresh_now(); }
            for action in output.actions { self.dispatch(ctx, action); }
            if output.quit_requested || output.hide_requested {
                self.collector.shutdown();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            self.poll_screenshot(ctx);
        }

        fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
            self.collector.shutdown();
        }
    }

    pub fn run(cli: CliOptions) -> eframe::Result<()> {
        if cli.screenshot_path.is_some() {
            crate::render_headless_screenshot(&cli);
            return Ok(());
        }
        let screenshot_failed = Arc::new(AtomicBool::new(false));
        let for_app = Arc::clone(&screenshot_failed);
        let viewport = egui::ViewportBuilder::default()
            .with_title("Dev Process Radar")
            .with_inner_size([DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT])
            .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT])
            .with_icon(crate::icon::app_window_icon());
        let result = eframe::run_native(
            "Dev Process Radar",
            eframe::NativeOptions { viewport, ..Default::default() },
            Box::new(move |cc| Ok(Box::new(RadarApp::new(cc, cli, for_app)))),
        );
        if screenshot_failed.load(Ordering::Acquire) { std::process::exit(1); }
        result
    }
}

#[cfg(not(target_os = "windows"))]
fn main() {
    let cli = match cli::CliOptions::from_env() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("error: {error}\n\n{}", cli::CliOptions::usage_text());
            std::process::exit(2);
        }
    };
    if cli.help_requested {
        println!("{}", cli::CliOptions::usage_text());
        return;
    }
    if let Err(error) = preview::run(cli) {
        eprintln!("radar-app: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn context_menu_and_confirm_modal_render_to_software_renderer() {
        let mut backend = collector_loop::CollectorBackend::demo(false);
        let snapshot = backend.collect_snapshot();
        backend.shutdown();

        const W: usize = 1280;
        const H: usize = 820;

        let render_step = |ctx: &egui::Context,
                           ui_state: &mut radar_ui::RadarUiState,
                           renderer: &mut sw_renderer::SoftwareRenderer,
                           rgba: &mut [u8],
                           events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(W as f32, H as f32),
                )),
                focused: true,
                events,
                ..Default::default()
            };
            let full_output = ctx.run(raw, |ctx| {
                let _ = ui_state.show_frame(ctx, &snapshot);
            });
            renderer.update_textures(&full_output.textures_delta);
            let primitives = ctx.tessellate(full_output.shapes, 1.0);
            let clear_rgba = ctx.style().visuals.panel_fill.to_array();
            renderer.render(
                rgba,
                W,
                H,
                1.0,
                clear_rgba,
                &primitives,
                sw_renderer::PixelFormat::Rgba,
            );
        };

        let ctx = egui::Context::default();
        let _ = fonts::install_system_fonts(&ctx);
        ctx.set_pixels_per_point(1.0);
        radar_ui::RadarUiState::apply_theme_mode(&ctx, true);

        let mut ui_state = radar_ui::RadarUiState::new();
        ui_state.set_dark_mode(true);
        let mut renderer = sw_renderer::SoftwareRenderer::new();
        let mut rgba = vec![0u8; W * H * 4];

        for _ in 0..2 {
            render_step(&ctx, &mut ui_state, &mut renderer, &mut rgba, Vec::new());
        }

        let pos = egui::Pos2::new(450.0, 145.0);
        render_step(
            &ctx,
            &mut ui_state,
            &mut renderer,
            &mut rgba,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        render_step(
            &ctx,
            &mut ui_state,
            &mut renderer,
            &mut rgba,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        // One extra settle pass for font glyphs inside freshly opened menu
        render_step(&ctx, &mut ui_state, &mut renderer, &mut rgba, Vec::new());
        assert!(ui_state.selected.is_some());

        let out_dir = std::env::var_os("RADAR_TEST_UX_PNG_DIR").map(PathBuf::from);
        if let Some(ref dir) = out_dir {
            let _ = std::fs::create_dir_all(dir);
            let png = png_writer::encode_rgba_png(W as u32, H as u32, &rgba).unwrap();
            std::fs::write(dir.join("ux_context_menu.png"), png).unwrap();
        }

        // Dismiss menu with Esc, then press Delete to render confirmation modal
        render_step(
            &ctx,
            &mut ui_state,
            &mut renderer,
            &mut rgba,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        render_step(
            &ctx,
            &mut ui_state,
            &mut renderer,
            &mut rgba,
            vec![egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: Some(egui::Key::Delete),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        render_step(&ctx, &mut ui_state, &mut renderer, &mut rgba, Vec::new());

        if let Some(ref dir) = out_dir {
            let png = png_writer::encode_rgba_png(W as u32, H as u32, &rgba).unwrap();
            std::fs::write(dir.join("ux_confirm_modal.png"), png).unwrap();
        }

        // Dismiss confirm modal, then open a sample PortOverflow popup for visual verification
        render_step(
            &ctx,
            &mut ui_state,
            &mut renderer,
            &mut rgba,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        radar_ui::context_menu::open_context_menu(
            &mut ui_state,
            &ctx,
            egui::Pos2::new(720.0, 175.0),
            radar_ui::context_menu::ContextMenuTarget::PortOverflow(
                radar_ui::context_menu::PortOverflowMenuData {
                    ports: vec![44885, 44961, 46031, 46247],
                    app_title: "admin-web".to_string(),
                    exe_name: Some("node.exe".to_string()),
                },
            ),
        );
        render_step(&ctx, &mut ui_state, &mut renderer, &mut rgba, Vec::new());
        if let Some(ref dir) = out_dir {
            let png = png_writer::encode_rgba_png(W as u32, H as u32, &rgba).unwrap();
            std::fs::write(dir.join("ux_port_overflow.png"), png).unwrap();
        }
    }

    #[test]
    fn real_rgba_exe_icons_render_through_software_renderer() {
        let mut backend = collector_loop::CollectorBackend::demo(false);
        let snapshot = backend.collect_snapshot();
        backend.shutdown();

        const W: usize = 1280;
        const H: usize = 820;

        let make_badge_rgba = |size: usize, accent: [u8; 3]| -> Vec<u8> {
            let mut buf = vec![0u8; size * size * 4];
            let center = (size as f32 - 1.0) * 0.5;
            let outer_r = size as f32 * 0.46;
            let inner_r = size as f32 * 0.22;
            for y in 0..size {
                for x in 0..size {
                    let dx = x as f32 - center;
                    let dy = y as f32 - center;
                    let dist = (dx * dx + dy * dy).sqrt();
                    let off = (y * size + x) * 4;
                    if dist <= inner_r {
                        buf[off] = 250;
                        buf[off + 1] = 250;
                        buf[off + 2] = 252;
                        buf[off + 3] = 255;
                    } else if dist <= outer_r {
                        buf[off] = accent[0];
                        buf[off + 1] = accent[1];
                        buf[off + 2] = accent[2];
                        buf[off + 3] = 255;
                    }
                }
            }
            buf
        };

        let ctx = egui::Context::default();
        let _ = fonts::install_system_fonts(&ctx);
        ctx.set_pixels_per_point(1.0);
        radar_ui::RadarUiState::apply_theme_mode(&ctx, true);

        let mut ui_state = radar_ui::RadarUiState::new();
        for (exe, color) in [
            (r"C:\Program Files\nodejs\node.exe", [16, 185, 129]),
            (
                r"C:\Users\dev\work\billing-api\.venv\Scripts\python.exe",
                [245, 158, 11],
            ),
            (
                r"C:\Users\dev\work\radar-backend\target\debug\radar-api.exe",
                [249, 115, 22],
            ),
            (r"C:\Users\dev\.cargo\bin\cargo.exe", [244, 63, 94]),
        ] {
            let key = radar_core::normalize_icon_cache_key(exe).expect("valid key");
            let rgba = make_badge_rgba(32, color);
            ui_state.ingest_exe_icon(&ctx, key, 32, 32, &rgba);
        }

        let mut renderer = sw_renderer::SoftwareRenderer::new();
        let mut out_rgba = vec![0u8; W * H * 4];
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(W as f32, H as f32),
                )),
                focused: true,
                ..Default::default()
            };
            let full_output = ctx.run(raw, |ctx| {
                let _ = ui_state.show_frame(ctx, &snapshot);
            });
            renderer.update_textures(&full_output.textures_delta);
            let primitives = ctx.tessellate(full_output.shapes, 1.0);
            let clear_rgba = ctx.style().visuals.panel_fill.to_array();
            renderer.render(
                &mut out_rgba,
                W,
                H,
                1.0,
                clear_rgba,
                &primitives,
                sw_renderer::PixelFormat::Rgba,
            );
        }

        // Verify amber icon pixels from python.exe actually rasterized into output buffer.
        assert!(
            out_rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[0] >= 225 && (135..=175).contains(&px[1]) && px[2] <= 35),
            "expected native RGBA icon pixels in SoftwareRenderer output"
        );

        let out_dir = std::env::var_os("RADAR_TEST_UX_PNG_DIR")
            .or_else(|| std::env::var_os("RADAR_UX_SCREENSHOT_DIR"))
            .map(PathBuf::from);
        if let Some(dir) = out_dir {
            let _ = std::fs::create_dir_all(&dir);
            let png = png_writer::encode_rgba_png(W as u32, H as u32, &out_rgba).unwrap();
            std::fs::write(dir.join("after_real_icons.png"), png).unwrap();
        }
    }
}
