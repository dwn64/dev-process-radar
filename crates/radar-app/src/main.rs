#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

//! `eframe` desktop application shell, background collector loop, Windows system tray +
//! global hotkey runtime, and automated screenshot harness for **Dev Process Radar**.

mod cli;
mod collector_loop;
mod fonts;
mod icon;
mod png_writer;
mod tray;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use radar_core::{ActionRequest, SystemSnapshot};
use radar_ui::RadarUiState;

use crate::cli::CliOptions;
use crate::collector_loop::{CollectorBackend, CollectorRuntime};
use crate::tray::{ShellEvent, TrayRuntime};

const DEFAULT_WINDOW_WIDTH: f32 = 1240.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 780.0;
const MIN_WINDOW_WIDTH: f32 = 880.0;
const MIN_WINDOW_HEIGHT: f32 = 540.0;

/// Number of rendered frames before requesting an automated screenshot so fonts & layout settle.
const SCREENSHOT_SETTLE_FRAMES: u32 = 4;
/// Safety ceiling on frames in `--screenshot` mode so CI never hangs indefinitely.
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
    tray: TrayRuntime,
    window_visible: Arc<AtomicBool>,
    quit_requested: Arc<AtomicBool>,
    screenshot: Option<ScreenshotCapture>,
}

impl RadarApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        cli: CliOptions,
        screenshot_failed: Arc<AtomicBool>,
    ) -> Self {
        let is_screenshot = cli.screenshot_path.is_some();
        let start_visible = !cli.start_hidden || !cfg!(target_os = "windows") || is_screenshot;

        let window_visible = Arc::new(AtomicBool::new(start_visible));
        // Keep collector paused in screenshot mode so the initial snapshot remains crisp and stable.
        let paused = Arc::new(AtomicBool::new(is_screenshot));
        let quit_requested = Arc::new(AtomicBool::new(false));

        let mut backend = if cli.use_demo_backend() {
            CollectorBackend::demo(cli.wsl_stopped)
        } else {
            CollectorBackend::native(cli.interval_ms)
        };

        // Collect one immediate snapshot when starting visible so frame 1 renders populated data.
        // When `--start-hidden` is active on Windows, skip polling completely until shown.
        let initial_snapshot = if start_visible {
            Arc::new(backend.collect_snapshot())
        } else {
            Arc::new(SystemSnapshot::default())
        };

        let repaint_ctx = cc.egui_ctx.clone();
        let collector = CollectorRuntime::spawn(
            backend,
            Duration::from_millis(cli.interval_ms),
            Arc::clone(&window_visible),
            Arc::clone(&paused),
            false,
            Arc::new(move || repaint_ctx.request_repaint()),
        );

        let tray_outcome = TrayRuntime::init(
            &cc.egui_ctx,
            cli.hotkey,
            Arc::clone(&window_visible),
            Arc::clone(&quit_requested),
            collector.cmd_sender(),
            !is_screenshot,
        );

        let _loaded_fonts = fonts::install_system_fonts(&cc.egui_ctx);
        RadarUiState::apply_theme_mode(&cc.egui_ctx, cli.dark_mode);
        let mut ui_state = RadarUiState::new();
        ui_state.set_tab(cli.initial_tab);
        ui_state.set_view_mode(cli.initial_view);
        ui_state.set_dark_mode(cli.dark_mode);
        ui_state.set_show_system(cli.show_system);
        ui_state.set_hotkey_label(cli.hotkey.display_label());
        if let Some(q) = cli.query {
            ui_state.set_query(q);
        }
        if cli.select_first && !ui_state.select_first_visible(&initial_snapshot) {
            ui_state.request_select_first();
        }
        for warning in tray_outcome.warnings {
            ui_state.push_toast(false, warning);
        }

        let screenshot = cli.screenshot_path.map(|path| ScreenshotCapture {
            path,
            frames_rendered: 0,
            requested: false,
            finished: false,
            failed_flag: screenshot_failed,
        });

        Self {
            ui_state,
            snapshot: initial_snapshot,
            collector,
            tray: tray_outcome.runtime,
            window_visible,
            quit_requested,
            screenshot,
        }
    }

    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.window_visible.store(false, Ordering::Release);
        self.collector.park();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn request_quit(&mut self, ctx: &egui::Context) {
        self.quit_requested.store(true, Ordering::Release);
        self.collector.shutdown();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn dispatch_action(&mut self, ctx: &egui::Context, action: ActionRequest) {
        match action {
            ActionRequest::RefreshNow => {
                self.collector.refresh_now();
            }
            ActionRequest::CopyText { text } => {
                ctx.copy_text(text);
                self.ui_state.push_toast(true, "Copied to clipboard");
            }
            other => {
                self.collector.execute_action(other);
            }
        }
    }

    fn poll_screenshot_capture(&mut self, ctx: &egui::Context) {
        let Some(cap) = self.screenshot.as_mut() else {
            return;
        };
        if cap.finished {
            return;
        }

        let captured_image = ctx.input(|i| {
            i.events.iter().find_map(|evt| match evt {
                egui::Event::Screenshot { image, .. } => Some(Arc::clone(image)),
                _ => None,
            })
        });

        if let Some(image) = captured_image {
            if let Err(err) = png_writer::write_color_image_png(&cap.path, &image, true) {
                eprintln!("radar-app: failed to save screenshot: {err}");
                cap.failed_flag.store(true, Ordering::Release);
            }
            cap.finished = true;
            self.quit_requested.store(true, Ordering::Release);
            self.collector.shutdown();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        cap.frames_rendered += 1;
        if !cap.requested && cap.frames_rendered >= SCREENSHOT_SETTLE_FRAMES {
            cap.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        } else if cap.frames_rendered >= SCREENSHOT_MAX_FRAMES {
            eprintln!(
                "radar-app: timed out waiting for screenshot after {} frames",
                cap.frames_rendered
            );
            cap.failed_flag.store(true, Ordering::Release);
            cap.finished = true;
            self.quit_requested.store(true, Ordering::Release);
            self.collector.shutdown();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        ctx.request_repaint();
    }
}

impl eframe::App for RadarApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Intercept window close button on Windows -> hide to tray unless Quit was chosen.
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested
            && !self.quit_requested.load(Ordering::Acquire)
            && self.screenshot.is_none()
            && self.tray.is_tray_active()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(ctx);
            return;
        }

        // Drain newest snapshot and off-thread action outcomes.
        let (latest_snapshot, outcomes) = self.collector.drain_events();
        if let Some(snap) = latest_snapshot {
            self.snapshot = snap;
        }
        for outcome in outcomes {
            self.ui_state.push_outcome(outcome);
        }

        // Drain tray/hotkey events.
        for evt in self.tray.drain_events() {
            match evt {
                ShellEvent::ShowWindow => {
                    self.window_visible.store(true, Ordering::Release);
                    self.ui_state.focus_search();
                }
                ShellEvent::HideWindow => {
                    self.window_visible.store(false, Ordering::Release);
                }
                ShellEvent::RefreshNow => {}
                ShellEvent::Quit => {
                    self.request_quit(ctx);
                    return;
                }
            }
        }

        let output = self.ui_state.show_frame(ctx, &self.snapshot);

        if self.screenshot.is_none() {
            self.collector.sync_paused(output.paused);
        }
        if output.refresh_requested {
            self.collector.refresh_now();
        }
        for action in output.actions {
            self.dispatch_action(ctx, action);
        }

        if output.quit_requested {
            self.request_quit(ctx);
            return;
        }
        if output.hide_requested {
            if self.tray.is_tray_active() {
                self.hide_to_tray(ctx);
                return;
            } else if self.screenshot.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }

        self.poll_screenshot_capture(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.collector.shutdown();
    }
}

fn main() -> eframe::Result<()> {
    let cli = match CliOptions::from_env() {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("error: {err}\n\n{}", CliOptions::usage_text());
            std::process::exit(2);
        }
    };

    if cli.help_requested {
        println!("{}", CliOptions::usage_text());
        return Ok(());
    }

    let start_visible =
        !cli.start_hidden || !cfg!(target_os = "windows") || cli.screenshot_path.is_some();

    let viewport = egui::ViewportBuilder::default()
        .with_title("Dev Process Radar")
        .with_inner_size([DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT])
        .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT])
        .with_icon(icon::app_window_icon())
        .with_visible(start_visible);

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let screenshot_failed = Arc::new(AtomicBool::new(false));
    let screenshot_failed_for_app = Arc::clone(&screenshot_failed);

    let run_result = eframe::run_native(
        "Dev Process Radar",
        options,
        Box::new(move |cc| Ok(Box::new(RadarApp::new(cc, cli, screenshot_failed_for_app)))),
    );

    if screenshot_failed.load(Ordering::Acquire) {
        std::process::exit(1);
    }

    run_result
}
