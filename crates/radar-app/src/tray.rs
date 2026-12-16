//! System tray icon, context menu, and global toggle hotkey lifecycle for **Dev Process Radar**.
//!
//! - On Windows (`#[cfg(target_os = "windows")]`), creates a native notification-area icon via
//!   `tray-icon` with our procedural 32×32 radar icon, context menu (`Show / Hide Radar`,
//!   `Refresh Now`, separator, `Quit`), and global toggle shortcut via `global-hotkey`.
//! - Uses `set_event_handler` callbacks so toggling visibility or quitting wakes `egui`/`winit`
//!   and the background collector thread immediately even while the window is hidden.
//! - On non-Windows hosts (Linux preview / CI), compiles as a lightweight no-op stub with the
//!   same public API.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::cli::HotkeySpec;
use crate::collector_loop::CollectorCommand;

/// Events delivered from the OS tray / global hotkey layer to the `eframe` UI loop.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEvent {
    ShowWindow,
    HideWindow,
    RefreshNow,
    Quit,
}

/// Result of initializing the tray icon & global hotkey subsystem.
pub struct TrayInitOutcome {
    pub runtime: TrayRuntime,
    /// Non-fatal startup warnings (e.g. another app already owns `Alt+Space`), surfaced as UI toasts.
    pub warnings: Vec<String>,
}

/// Platform tray & global hotkey runtime handle (must remain alive for the app's lifetime).
pub struct TrayRuntime {
    shell_rx: Receiver<ShellEvent>,
    tray_active: bool,
    #[cfg(target_os = "windows")]
    _tray_icon: Option<tray_icon::TrayIcon>,
    #[cfg(target_os = "windows")]
    hotkey_manager: Option<global_hotkey::GlobalHotKeyManager>,
    #[cfg(target_os = "windows")]
    registered_hotkey: Option<global_hotkey::hotkey::HotKey>,
}

impl TrayRuntime {
    /// Initialize the platform tray icon and global hotkey listener.
    ///
    /// Pass `enabled = false` in automated headless/screenshot modes so no OS tray icon or
    /// global shortcut is registered.
    pub fn init(
        ctx: &egui::Context,
        hotkey: HotkeySpec,
        window_visible: Arc<AtomicBool>,
        quit_requested: Arc<AtomicBool>,
        collector_tx: Sender<CollectorCommand>,
        enabled: bool,
    ) -> TrayInitOutcome {
        #[cfg(target_os = "windows")]
        {
            if enabled {
                return init_windows(ctx, hotkey, window_visible, quit_requested, collector_tx);
            }
        }

        #[cfg(not(target_os = "windows"))]
        let _ = (ctx, hotkey, window_visible, quit_requested, collector_tx, enabled);

        let (_tx, shell_rx) = unbounded();
        TrayInitOutcome {
            runtime: Self {
                shell_rx,
                tray_active: false,
                #[cfg(target_os = "windows")]
                _tray_icon: None,
                #[cfg(target_os = "windows")]
                hotkey_manager: None,
                #[cfg(target_os = "windows")]
                registered_hotkey: None,
            },
            warnings: Vec::new(),
        }
    }

    /// True if a native system tray icon is active and the window can safely hide to tray on close.
    pub fn is_tray_active(&self) -> bool {
        self.tray_active
    }

    /// Drain all pending shell events queued since the last frame.
    pub fn drain_events(&self) -> Vec<ShellEvent> {
        let mut events = Vec::new();
        while let Ok(evt) = self.shell_rx.try_recv() {
            events.push(evt);
        }
        events
    }
}

#[cfg(target_os = "windows")]
impl Drop for TrayRuntime {
    fn drop(&mut self) {
        if let (Some(manager), Some(hotkey)) = (&self.hotkey_manager, self.registered_hotkey) {
            let _ = manager.unregister(hotkey);
        }
        let _ = tray_icon::menu::MenuEvent::set_event_handler(None);
    }
}

#[cfg(target_os = "windows")]
const MENU_ID_TOGGLE: &str = "radar.tray.toggle";
#[cfg(target_os = "windows")]
const MENU_ID_REFRESH: &str = "radar.tray.refresh";
#[cfg(target_os = "windows")]
const MENU_ID_QUIT: &str = "radar.tray.quit";

/// Fixed GUID so Windows remembers the user's taskbar tray pin preference across launches.
#[cfg(target_os = "windows")]
const TRAY_ICON_GUID: u128 = 0xD3F0_94A1_7B2C_4E88_9A15_6F0C_12B4_88E1;

#[cfg(target_os = "windows")]
#[derive(Clone)]
struct WindowToggleBridge {
    ctx: egui::Context,
    window_visible: Arc<AtomicBool>,
    quit_requested: Arc<AtomicBool>,
    collector_tx: Sender<CollectorCommand>,
    shell_tx: Sender<ShellEvent>,
}

#[cfg(target_os = "windows")]
impl WindowToggleBridge {
    fn show(&self) {
        use std::sync::atomic::Ordering;

        self.window_visible.store(true, Ordering::Release);
        let _ = self.collector_tx.send(CollectorCommand::Wake);
        let _ = self.shell_tx.send(ShellEvent::ShowWindow);
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Visible(true));
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.ctx.request_repaint();
    }

    fn hide(&self) {
        use std::sync::atomic::Ordering;

        self.window_visible.store(false, Ordering::Release);
        let _ = self.collector_tx.send(CollectorCommand::Park);
        let _ = self.shell_tx.send(ShellEvent::HideWindow);
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn toggle(&self) {
        use std::sync::atomic::Ordering;

        if self.window_visible.load(Ordering::Acquire) {
            self.hide();
        } else {
            self.show();
        }
    }

    fn refresh_now(&self) {
        let _ = self.collector_tx.send(CollectorCommand::RefreshNow);
        let _ = self.shell_tx.send(ShellEvent::RefreshNow);
        self.ctx.request_repaint();
    }

    fn quit(&self) {
        use std::sync::atomic::Ordering;

        self.quit_requested.store(true, Ordering::Release);
        let _ = self.collector_tx.send(CollectorCommand::Shutdown);
        let _ = self.shell_tx.send(ShellEvent::Quit);
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        self.ctx.request_repaint();
    }
}

#[cfg(target_os = "windows")]
fn init_windows(
    ctx: &egui::Context,
    hotkey_spec: HotkeySpec,
    window_visible: Arc<AtomicBool>,
    quit_requested: Arc<AtomicBool>,
    collector_tx: Sender<CollectorCommand>,
) -> TrayInitOutcome {
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    use crate::icon::{generate_radar_icon_rgba, TRAY_ICON_SIZE};

    let (shell_tx, shell_rx) = unbounded();
    let bridge = WindowToggleBridge {
        ctx: ctx.clone(),
        window_visible,
        quit_requested,
        collector_tx,
        shell_tx,
    };

    let mut warnings = Vec::new();

    // 1. Register tray icon + context menu.
    let tray_icon = (|| -> Result<tray_icon::TrayIcon, String> {
        let toggle_label = format!("Show / Hide Radar ({})", hotkey_spec.display_label());
        let item_toggle = MenuItem::with_id(MENU_ID_TOGGLE, toggle_label, true, None);
        let item_refresh = MenuItem::with_id(MENU_ID_REFRESH, "Refresh Now", true, None);
        let separator = PredefinedMenuItem::separator();
        let item_quit = MenuItem::with_id(MENU_ID_QUIT, "Quit", true, None);

        let menu = Menu::with_items(&[&item_toggle, &item_refresh, &separator, &item_quit])
            .map_err(|e| format!("failed to build tray menu: {e}"))?;

        let rgba = generate_radar_icon_rgba(TRAY_ICON_SIZE);
        let icon = Icon::from_rgba(rgba, TRAY_ICON_SIZE, TRAY_ICON_SIZE)
            .map_err(|e| format!("failed to construct tray RGBA icon: {e}"))?;

        TrayIconBuilder::new()
            .with_tooltip("Dev Process Radar")
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .with_guid(TRAY_ICON_GUID)
            .build()
            .map_err(|e| format!("failed to register Windows tray icon: {e}"))
    })();

    let tray_icon = match tray_icon {
        Ok(icon) => {
            let click_bridge = bridge.clone();
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    click_bridge.toggle();
                }
            }));

            let menu_bridge = bridge.clone();
            let _ = MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                match event.id.as_ref() {
                    MENU_ID_TOGGLE => menu_bridge.toggle(),
                    MENU_ID_REFRESH => menu_bridge.refresh_now(),
                    MENU_ID_QUIT => menu_bridge.quit(),
                    _ => {}
                }
            })));

            Some(icon)
        }
        Err(err) => {
            warnings.push(err);
            None
        }
    };

    // 2. Register global toggle hotkey (degrades gracefully if already owned by another app).
    let (hotkey_manager, registered_hotkey) = match GlobalHotKeyManager::new() {
        Ok(manager) => {
            let native_hotkey = to_global_hotkey(hotkey_spec);
            let expected_id = native_hotkey.id();
            match manager.register(native_hotkey) {
                Ok(()) => {
                    let hk_bridge = bridge;
                    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
                        if event.id == expected_id && event.state == HotKeyState::Pressed {
                            hk_bridge.toggle();
                        }
                    }));
                    (Some(manager), Some(native_hotkey))
                }
                Err(err) => {
                    warnings.push(format!(
                        "Global hotkey {} is unavailable ({err}); use the tray icon or pass --hotkey Ctrl+Alt+P",
                        hotkey_spec.display_label()
                    ));
                    (Some(manager), None)
                }
            }
        }
        Err(err) => {
            warnings.push(format!(
                "Could not initialize global hotkey manager ({err}); tray icon remains available"
            ));
            (None, None)
        }
    };

    let tray_active = tray_icon.is_some();

    TrayInitOutcome {
        runtime: TrayRuntime {
            shell_rx,
            tray_active,
            _tray_icon: tray_icon,
            hotkey_manager,
            registered_hotkey,
        },
        warnings,
    }
}

#[cfg(target_os = "windows")]
fn to_global_hotkey(spec: HotkeySpec) -> global_hotkey::hotkey::HotKey {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};

    use crate::cli::HotkeyKey;

    let mut mods = Modifiers::empty();
    if spec.ctrl {
        mods |= Modifiers::CONTROL;
    }
    if spec.alt {
        mods |= Modifiers::ALT;
    }
    if spec.shift {
        mods |= Modifiers::SHIFT;
    }
    if spec.meta {
        mods |= Modifiers::META;
    }

    let code = match spec.key {
        HotkeyKey::Space => Code::Space,
        HotkeyKey::Letter(c) => match c.to_ascii_uppercase() {
            'A' => Code::KeyA,
            'B' => Code::KeyB,
            'C' => Code::KeyC,
            'D' => Code::KeyD,
            'E' => Code::KeyE,
            'F' => Code::KeyF,
            'G' => Code::KeyG,
            'H' => Code::KeyH,
            'I' => Code::KeyI,
            'J' => Code::KeyJ,
            'K' => Code::KeyK,
            'L' => Code::KeyL,
            'M' => Code::KeyM,
            'N' => Code::KeyN,
            'O' => Code::KeyO,
            'P' => Code::KeyP,
            'Q' => Code::KeyQ,
            'R' => Code::KeyR,
            'S' => Code::KeyS,
            'T' => Code::KeyT,
            'U' => Code::KeyU,
            'V' => Code::KeyV,
            'W' => Code::KeyW,
            'X' => Code::KeyX,
            'Y' => Code::KeyY,
            'Z' => Code::KeyZ,
            _ => Code::Space,
        },
        HotkeyKey::Digit(d) => match d {
            0 => Code::Digit0,
            1 => Code::Digit1,
            2 => Code::Digit2,
            3 => Code::Digit3,
            4 => Code::Digit4,
            5 => Code::Digit5,
            6 => Code::Digit6,
            7 => Code::Digit7,
            8 => Code::Digit8,
            _ => Code::Digit9,
        },
        HotkeyKey::Function(n) => match n {
            1 => Code::F1,
            2 => Code::F2,
            3 => Code::F3,
            4 => Code::F4,
            5 => Code::F5,
            6 => Code::F6,
            7 => Code::F7,
            8 => Code::F8,
            9 => Code::F9,
            10 => Code::F10,
            11 => Code::F11,
            12 => Code::F12,
            13 => Code::F13,
            14 => Code::F14,
            15 => Code::F15,
            16 => Code::F16,
            17 => Code::F17,
            18 => Code::F18,
            19 => Code::F19,
            20 => Code::F20,
            21 => Code::F21,
            22 => Code::F22,
            23 => Code::F23,
            _ => Code::F24,
        },
        HotkeyKey::Tab => Code::Tab,
        HotkeyKey::Enter => Code::Enter,
        HotkeyKey::Escape => Code::Escape,
        HotkeyKey::Backquote => Code::Backquote,
        HotkeyKey::Minus => Code::Minus,
        HotkeyKey::Equal => Code::Equal,
        HotkeyKey::BracketLeft => Code::BracketLeft,
        HotkeyKey::BracketRight => Code::BracketRight,
        HotkeyKey::Backslash => Code::Backslash,
        HotkeyKey::Semicolon => Code::Semicolon,
        HotkeyKey::Quote => Code::Quote,
        HotkeyKey::Comma => Code::Comma,
        HotkeyKey::Period => Code::Period,
        HotkeyKey::Slash => Code::Slash,
        HotkeyKey::ArrowUp => Code::ArrowUp,
        HotkeyKey::ArrowDown => Code::ArrowDown,
        HotkeyKey::ArrowLeft => Code::ArrowLeft,
        HotkeyKey::ArrowRight => Code::ArrowRight,
        HotkeyKey::Home => Code::Home,
        HotkeyKey::End => Code::End,
        HotkeyKey::PageUp => Code::PageUp,
        HotkeyKey::PageDown => Code::PageDown,
        HotkeyKey::Insert => Code::Insert,
        HotkeyKey::Delete => Code::Delete,
    };

    let mods_opt = if mods.is_empty() { None } else { Some(mods) };
    HotKey::new(mods_opt, code)
}
