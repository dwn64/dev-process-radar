//! Native Win32 tray host, per-monitor DPI window, GDI DIBSection blitter, and
//! destroy-on-hide lifecycle manager for **Dev Process Radar** on Windows.
//!
//! Architecture goals:
//! 1. **Zero tray hangs**: Quit synchronously tears down the tray icon, hotkey,
//!    and window and terminates the collector with a bounded 400ms timeout.
//! 2. **Minimal resident memory (~3-6 MB in tray)**: Hiding to tray destroys the
//!    Win32 HWND, drops `egui::Context`, `SoftwareRenderer` textures, DIBSection
//!    backbuffer, `RadarUiState`, and snapshot, parks the collector, and calls
//!    `SetProcessWorkingSetSizeEx(..., usize::MAX, usize::MAX, 0)` to trim RAM.
//! 3. **Zero GPU driver overhead**: No `OPENGL32.dll`, no swapchain, pure CPU
//!    `SoftwareRenderer` blitted via `BitBlt` into `BeginPaint`.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, OutputCommand, PointerButton, Pos2, RawInput, Rect, Vec2};
use radar_core::{ActionOutcome, ActionRequest, SystemSnapshot};
use radar_ui::ports_view::{PortQuickFilter, PortSortKey};
use radar_ui::processes_view::ProcessSortKey;
use radar_ui::{QuickFilter, RadarUiState, UiTab, ViewMode};
use radar_win::icons::ExtractedIcon;
use windows_sys::Win32::Foundation::{
    GlobalFree, HGLOBAL, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, ClientToScreen, CreateBitmap,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint,
    GetDC, GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromPoint, MonitorFromRect, MonitorFromWindow, PAINTSTRUCT, ReleaseDC,
    SRCCOPY, ScreenToClient, SelectObject,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, SetProcessWorkingSetSizeEx,
};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentProcess, GetCurrentThreadId};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, GetKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    RegisterHotKey, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, UnregisterHotKey, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_F1, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_OEM_2, VK_OEM_4, VK_OEM_6,
    VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BringWindowToTop, CreateIconIndirect, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    EndMenu, GWLP_USERDATA, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, HCURSOR, HICON, ICON_BIG,
    ICON_SMALL, ICONINFO, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZEALL,
    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT, IsIconic, IsWindow, IsZoomed,
    KillTimer, LoadCursorW, MF_SEPARATOR, MF_STRING, MINMAXINFO, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SIZE_MINIMIZED, SW_MAXIMIZE,
    SW_RESTORE, SW_SHOW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
    TranslateMessage, WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_DPICHANGED, WM_ENDSESSION, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_HOTKEY, WM_KEYDOWN,
    WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_NULL, WM_PAINT,
    WM_QUERYENDSESSION, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS,
    WM_SETICON, WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_XBUTTONDOWN, WM_XBUTTONUP,
    WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_OVERLAPPEDWINDOW, WS_POPUP,
};

use crate::cli::CliOptions;
use crate::collector_loop::{CollectorBackend, CollectorRuntime};
use crate::sw_renderer::{PixelFormat, SoftwareRenderer};
use crate::{fonts, icon, render_headless_screenshot, tray};

const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_APP_COLLECTOR_UPDATE: u32 = WM_APP + 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_REPAINT_ID: usize = 1;
const HOTKEY_ID: i32 = 1;
const TRAY_ICON_ID: u32 = 1;

const CMD_OPEN: usize = 1001;
const CMD_REFRESH: usize = 1002;
const CMD_QUIT: usize = 1003;
const CMD_HIDE: usize = 1004;

const CF_UNICODETEXT_FMT: u32 = 13;
const INITIAL_WIDTH_PT: i32 = 1240;
const INITIAL_HEIGHT_PT: i32 = 820;
const MIN_WIDTH_PT: i32 = 900;
const MIN_HEIGHT_PT: i32 = 560;

#[derive(Clone, Copy)]
struct SendHwnd(isize);

unsafe impl Send for SendHwnd {}
unsafe impl Sync for SendHwnd {}

impl SendHwnd {
    fn from_hwnd(hwnd: HWND) -> Self {
        Self(hwnd as isize)
    }

    fn as_hwnd(self) -> HWND {
        self.0 as HWND
    }
}

/// Top-down 32bpp BGRA DIBSection compatible with fast `BitBlt`.
struct DibBackbuffer {
    hdc_mem: HDC,
    hbm: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: usize,
    height: usize,
    byte_len: usize,
}

impl DibBackbuffer {
    fn new(ref_hwnd: HWND, width: usize, height: usize) -> Option<Self> {
        let w = width.max(1);
        let h = height.max(1);
        let byte_len = w.checked_mul(h)?.checked_mul(4)?;

        unsafe {
            let screen_dc = GetDC(ref_hwnd);
            let hdc_mem = CreateCompatibleDC(screen_dc);
            if !screen_dc.is_null() {
                ReleaseDC(ref_hwnd, screen_dc);
            }
            if hdc_mem.is_null() {
                return None;
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // Top-down DIB matches sw_renderer row order
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut c_void = null_mut();
            let hbm = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if hbm.is_null() || bits.is_null() {
                if !hbm.is_null() {
                    DeleteObject(hbm as HGDIOBJ);
                }
                DeleteDC(hdc_mem);
                return None;
            }

            let old_obj = SelectObject(hdc_mem, hbm as HGDIOBJ);
            Some(Self {
                hdc_mem,
                hbm,
                old_obj,
                bits: bits as *mut u8,
                width: w,
                height: h,
                byte_len,
            })
        }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.byte_len) }
    }
}

impl Drop for DibBackbuffer {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc_mem.is_null() {
                if !self.old_obj.is_null() {
                    SelectObject(self.hdc_mem, self.old_obj);
                }
                if !self.hbm.is_null() {
                    DeleteObject(self.hbm as HGDIOBJ);
                }
                DeleteDC(self.hdc_mem);
            }
        }
    }
}

struct WindowPrefs {
    rect: Option<RECT>,
    was_maximized: bool,
    dark_mode: bool,
    tab: UiTab,
    view_mode: ViewMode,
    show_system: bool,
    sidebar_open: bool,
    paused: bool,
    query: String,
    quick_filter: QuickFilter,
    port_quick_filter: PortQuickFilter,
    process_sort: ProcessSortKey,
    process_sort_descending: bool,
    port_sort: PortSortKey,
    port_sort_descending: bool,
    initial_select_first_pending: bool,
}

impl WindowPrefs {
    fn from_cli(cli: &CliOptions) -> Self {
        let default_proc_sort = ProcessSortKey::default();
        let default_port_sort = PortSortKey::default();
        Self {
            rect: None,
            was_maximized: false,
            dark_mode: cli.dark_mode,
            tab: cli.initial_tab,
            view_mode: cli.initial_view,
            show_system: cli.show_system,
            sidebar_open: !cli.sidebar_collapsed,
            paused: false,
            query: cli.query.clone().unwrap_or_default(),
            quick_filter: QuickFilter::default(),
            port_quick_filter: PortQuickFilter::default(),
            process_sort: default_proc_sort,
            process_sort_descending: default_proc_sort.default_descending(),
            port_sort: default_port_sort,
            port_sort_descending: default_port_sort.default_descending(),
            initial_select_first_pending: cli.select_first,
        }
    }

    fn save_from_session(&mut self, session: &ActiveWindowSession) {
        self.dark_mode = session.ui_state.is_dark_mode();
        self.tab = session.ui_state.active_tab;
        self.view_mode = session.ui_state.view_mode;
        self.show_system = session.ui_state.filter.show_system;
        self.sidebar_open = session.ui_state.is_sidebar_open();
        self.paused = session.ui_state.is_paused();
        self.query = session.ui_state.filter.query.clone();
        self.quick_filter = session.ui_state.quick_filter;
        self.port_quick_filter = session.ui_state.port_quick_filter;
        let (proc_sort, proc_desc) = session.ui_state.process_sort();
        self.process_sort = proc_sort;
        self.process_sort_descending = proc_desc;
        let (port_sort, port_desc) = session.ui_state.port_sort();
        self.port_sort = port_sort;
        self.port_sort_descending = port_desc;
    }

    fn capture_hwnd_geometry(&mut self, hwnd: HWND) {
        let mut rect = RECT::default();
        unsafe {
            if IsWindow(hwnd) != 0 {
                let zoomed = IsZoomed(hwnd) != 0;
                self.was_maximized = zoomed;
                if IsIconic(hwnd) == 0
                    && !zoomed
                    && GetWindowRect(hwnd, &mut rect) != 0
                    && (rect.right - rect.left) >= 240
                    && (rect.bottom - rect.top) >= 180
                {
                    self.rect = Some(rect);
                }
            }
        }
    }
}

/// All live window + `egui` + texture + DIB resources.
/// Dropped completely whenever the window is hidden to the system tray.
struct ActiveWindowSession {
    hwnd: HWND,
    generation: u64,
    dpi: u32,
    client_w: usize,
    client_h: usize,
    minimized: bool,
    focused: bool,
    tracking_mouse_leave: bool,
    buttons_down: u8,
    releasing_capture: bool,
    pending_surrogate: Option<u16>,
    start_time: Instant,
    ctx: egui::Context,
    ui_state: RadarUiState,
    renderer: SoftwareRenderer,
    dib: Option<DibBackbuffer>,
    pending_events: Vec<Event>,
    cursor_icon: egui::CursorIcon,
    needs_redraw: bool,
    last_dark_mode: bool,
}

impl ActiveWindowSession {
    fn pixels_per_point(&self) -> f32 {
        (self.dpi as f32 / 96.0).max(1.0)
    }

    fn logical_size(&self) -> Vec2 {
        let ppp = self.pixels_per_point();
        Vec2::new(self.client_w as f32 / ppp, self.client_h as f32 / ppp)
    }

    fn ensure_dib(&mut self) {
        if self.client_w == 0 || self.client_h == 0 {
            return;
        }
        let recreate = self
            .dib
            .as_ref()
            .is_none_or(|d| d.width != self.client_w || d.height != self.client_h);
        if recreate {
            self.dib = DibBackbuffer::new(self.hwnd, self.client_w, self.client_h);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameSignal {
    Continue,
    Hide,
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimerAction {
    Kill,
    SetMs(u32),
}

struct FrameStepResult {
    signal: FrameSignal,
    dark_mode_changed: Option<bool>,
    clipboard_copies: Vec<String>,
    timer_action: TimerAction,
}

#[derive(Clone, Copy)]
enum ToggleDecision {
    Noop,
    Show,
    Hide(HWND, u64),
    BringToFront(HWND),
}

#[derive(Clone, Copy)]
enum CaptureAction {
    None,
    FocusAndCapture,
    Release,
}

struct HostController {
    cli: CliOptions,
    runtime: Option<CollectorRuntime>,
    tray_hwnd: HWND,
    taskbar_created_msg: u32,
    tray_icon_small: HICON,
    window_icon_big: HICON,
    hotkey_registered: bool,
    latest_snapshot: Option<Arc<SystemSnapshot>>,
    pending_outcomes: Vec<ActionOutcome>,
    pending_icons: Vec<(String, Arc<ExtractedIcon>)>,
    prefs: WindowPrefs,
    active_window: Option<ActiveWindowSession>,
    next_generation: u64,
    creating_window: bool,
    menu_open: bool,
    last_tray_show_at: Option<Instant>,
    quitting: bool,
}

/// Entrypoint for Windows native host (or headless screenshot generation).
pub fn run(cli: CliOptions) {
    if cli.screenshot_path.is_some() {
        render_headless_screenshot(&cli);
        return;
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let hinstance = unsafe { GetModuleHandleW(null_mut()) };
    let tray_class = wide_null("DevProcessRadarTrayWindow");
    let main_class = wide_null("DevProcessRadarMainWindow");
    let taskbar_created_msg = unsafe {
        RegisterWindowMessageW(wide_null("TaskbarCreated").as_ptr())
    };

    register_window_class(hinstance, &tray_class, Some(tray_wnd_proc), null_mut());
    register_window_class(hinstance, &main_class, Some(main_wnd_proc), null_mut());

    // Hidden popup (NOT HWND_MESSAGE) so `TaskbarCreated` broadcasts arrive on Explorer restart.
    let tray_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            tray_class.as_ptr(),
            wide_null("Dev Process Radar Tray").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null_mut(),
        )
    };
    if tray_hwnd.is_null() {
        eprintln!("Failed to initialize Win32 tray host window");
        std::process::exit(1);
    }

    let tray_rgba = icon::generate_radar_icon_rgba(icon::TRAY_ICON_SIZE);
    let win_rgba = icon::generate_radar_icon_rgba(icon::WINDOW_ICON_SIZE);
    let tray_icon_small = create_hicon_from_rgba(&tray_rgba, icon::TRAY_ICON_SIZE);
    let window_icon_big = create_hicon_from_rgba(&win_rgba, icon::WINDOW_ICON_SIZE);

    let backend = if cli.use_demo_backend() {
        CollectorBackend::demo(cli.wsl_stopped)
    } else {
        CollectorBackend::native(cli.interval_ms)
    };
    let send_tray = SendHwnd::from_hwnd(tray_hwnd);
    let start_visible = !cli.start_hidden;
    let runtime = CollectorRuntime::spawn(
        backend,
        Duration::from_millis(cli.interval_ms),
        Arc::new(AtomicBool::new(start_visible)),
        Arc::new(AtomicBool::new(false)),
        true,
        Arc::new(move || unsafe {
            let _ = PostMessageW(send_tray.as_hwnd(), WM_APP_COLLECTOR_UPDATE, 0, 0);
        }),
    );

    let prefs = WindowPrefs::from_cli(&cli);
    let controller = Box::new(RefCell::new(HostController {
        cli: cli.clone(),
        runtime: Some(runtime),
        tray_hwnd,
        taskbar_created_msg,
        tray_icon_small,
        window_icon_big,
        hotkey_registered: false,
        latest_snapshot: None,
        pending_outcomes: Vec::new(),
        pending_icons: Vec::new(),
        prefs,
        active_window: None,
        next_generation: 1,
        creating_window: false,
        menu_open: false,
        last_tray_show_at: None,
        quitting: false,
    }));
    let ctrl_ptr = Box::into_raw(controller);

    unsafe {
        SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, ctrl_ptr as isize);
    }

    add_tray_icon(tray_hwnd, tray_icon_small, "Dev Process Radar");

    if let Some(spec) = cli.hotkey {
        let mut mods = MOD_NOREPEAT;
        if spec.ctrl {
            mods |= MOD_CONTROL;
        }
        if spec.alt {
            mods |= MOD_ALT;
        }
        if spec.shift {
            mods |= MOD_SHIFT;
        }
        if spec.meta {
            mods |= MOD_WIN;
        }
        let vk = tray::virtual_key(spec.key);
        if vk != 0 {
            let ok = unsafe { RegisterHotKey(tray_hwnd, HOTKEY_ID, mods, vk) };
            if ok != 0 {
                if let Ok(mut ctrl) = (unsafe { &*ctrl_ptr }).try_borrow_mut() {
                    ctrl.hotkey_registered = true;
                }
            } else {
                eprintln!(
                    "warning: global hotkey '{}' could not be registered; tray click remains active",
                    spec.display_label()
                );
            }
        }
    }

    if start_visible {
        HostController::show_window_unlocked(ctrl_ptr, false);
    } else {
        trim_working_set();
    }

    // Standard Win32 message loop: returns cleanly as soon as PostQuitMessage(0) executes.
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Reclaim controller after message loop terminates.
    unsafe {
        SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, 0);
        let ctrl_box = Box::from_raw(ctrl_ptr);
        let mut ctrl = ctrl_box.into_inner();
        ctrl.cleanup_on_exit();
    }
}

impl HostController {
    fn show_window_unlocked(ctrl_ptr: *mut RefCell<HostController>, from_tray: bool) {
        // Phase 1: Inspect controller state under a short borrow (never held across Win32 calls).
        enum ShowPrep {
            Done,
            ActivateExisting { hwnd: HWND },
            CreateNew {
                tray_hwnd: HWND,
                saved_rect: Option<RECT>,
                was_maximized: bool,
                dark_mode: bool,
                tab: UiTab,
                view_mode: ViewMode,
                show_system: bool,
                sidebar_open: bool,
                paused: bool,
                query: String,
                quick_filter: QuickFilter,
                port_quick_filter: PortQuickFilter,
                process_sort: ProcessSortKey,
                process_sort_descending: bool,
                port_sort: PortSortKey,
                port_sort_descending: bool,
                select_first: bool,
                hotkey_label: String,
                window_icon_big: HICON,
                tray_icon_small: HICON,
            },
        }

        let prep = {
            let Ok(mut ctrl) = (unsafe { &*ctrl_ptr }).try_borrow_mut() else {
                return;
            };
            if ctrl.quitting || ctrl.creating_window {
                ShowPrep::Done
            } else if ctrl
                .active_window
                .as_ref()
                .is_some_and(|s| unsafe { IsWindow(s.hwnd) != 0 })
            {
                let hwnd = ctrl.active_window.as_ref().unwrap().hwnd;
                if let Some(session) = ctrl.active_window.as_mut() {
                    session.minimized = false;
                    session.needs_redraw = true;
                }
                if from_tray {
                    ctrl.last_tray_show_at = Some(Instant::now());
                }
                if let Some(rt) = ctrl.runtime.as_ref() {
                    rt.wake_and_refresh();
                }
                ShowPrep::ActivateExisting { hwnd }
            } else {
                if ctrl.active_window.take().is_some() {
                    ctrl.latest_snapshot = None;
                    ctrl.pending_outcomes.clear();
                    ctrl.pending_icons.clear();
                }
                ctrl.creating_window = true;
                let select_first = ctrl.prefs.initial_select_first_pending;
                ctrl.prefs.initial_select_first_pending = false;
                ShowPrep::CreateNew {
                    tray_hwnd: ctrl.tray_hwnd,
                    saved_rect: ctrl.prefs.rect,
                    was_maximized: ctrl.prefs.was_maximized,
                    dark_mode: ctrl.prefs.dark_mode,
                    tab: ctrl.prefs.tab,
                    view_mode: ctrl.prefs.view_mode,
                    show_system: ctrl.prefs.show_system,
                    sidebar_open: ctrl.prefs.sidebar_open,
                    paused: ctrl.prefs.paused,
                    query: ctrl.prefs.query.clone(),
                    quick_filter: ctrl.prefs.quick_filter,
                    port_quick_filter: ctrl.prefs.port_quick_filter,
                    process_sort: ctrl.prefs.process_sort,
                    process_sort_descending: ctrl.prefs.process_sort_descending,
                    port_sort: ctrl.prefs.port_sort,
                    port_sort_descending: ctrl.prefs.port_sort_descending,
                    select_first,
                    hotkey_label: if ctrl.hotkey_registered {
                        ctrl.cli
                            .hotkey
                            .map(|h| h.display_label())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    },
                    window_icon_big: ctrl.window_icon_big,
                    tray_icon_small: ctrl.tray_icon_small,
                }
            }
        };

        let (
            tray_hwnd,
            saved_rect,
            was_maximized,
            dark_mode,
            tab,
            view_mode,
            show_system,
            sidebar_open,
            paused,
            query,
            quick_filter,
            port_quick_filter,
            process_sort,
            process_sort_descending,
            port_sort,
            port_sort_descending,
            select_first,
            hotkey_label,
            window_icon_big,
            tray_icon_small,
        ) = match prep {
            ShowPrep::Done => return,
            ShowPrep::ActivateExisting { hwnd } => {
                let zoomed = unsafe { IsZoomed(hwnd) != 0 };
                bring_to_foreground(hwnd, zoomed);
                unsafe {
                    let _ = InvalidateRect(hwnd, null_mut(), 0);
                }
                return;
            }
            ShowPrep::CreateNew {
                tray_hwnd,
                saved_rect,
                was_maximized,
                dark_mode,
                tab,
                view_mode,
                show_system,
                sidebar_open,
                paused,
                query,
                quick_filter,
                port_quick_filter,
                process_sort,
                process_sort_descending,
                port_sort,
                port_sort_descending,
                select_first,
                hotkey_label,
                window_icon_big,
                tray_icon_small,
            } => (
                tray_hwnd,
                saved_rect,
                was_maximized,
                dark_mode,
                tab,
                view_mode,
                show_system,
                sidebar_open,
                paused,
                query,
                quick_filter,
                port_quick_filter,
                process_sort,
                process_sort_descending,
                port_sort,
                port_sort_descending,
                select_first,
                hotkey_label,
                window_icon_big,
                tray_icon_small,
            ),
        };

        // Ensure `creating_window` always clears even if creation aborts early.
        struct CreatingGuard(*mut RefCell<HostController>);
        impl Drop for CreatingGuard {
            fn drop(&mut self) {
                if let Ok(mut ctrl) = (unsafe { &*self.0 }).try_borrow_mut() {
                    ctrl.creating_window = false;
                }
            }
        }
        let _creating_guard = CreatingGuard(ctrl_ptr);

        // Phase 2 (Unlocked): Create native HWND, configure DPI/DWM/icons, build egui session.
        let hinstance = unsafe { GetModuleHandleW(null_mut()) };
        let class_name = wide_null("DevProcessRadarMainWindow");
        let title = wide_null("Dev Process Radar");

        let (x, y, width, height) = initial_window_rect(tray_hwnd, saved_rect);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_APPWINDOW,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                x,
                y,
                width,
                height,
                null_mut(),
                null_mut(),
                hinstance,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            return;
        }

        unsafe {
            if !window_icon_big.is_null() {
                let _ = PostMessageW(hwnd, WM_SETICON, ICON_BIG as usize, window_icon_big as isize);
            }
            if !tray_icon_small.is_null() {
                let _ = PostMessageW(
                    hwnd,
                    WM_SETICON,
                    ICON_SMALL as usize,
                    tray_icon_small as isize,
                );
            }
        }
        apply_dark_titlebar(hwnd, dark_mode);

        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let mut client_rect = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut client_rect);
        }
        let client_w = (client_rect.right - client_rect.left).max(1) as usize;
        let client_h = (client_rect.bottom - client_rect.top).max(1) as usize;

        let ctx = egui::Context::default();
        let _loaded_fonts = fonts::install_system_fonts(&ctx);
        let ppp = (dpi as f32 / 96.0).max(1.0);
        ctx.set_pixels_per_point(ppp);

        let mut ui_state = RadarUiState::new();
        RadarUiState::apply_theme_mode(&ctx, dark_mode);
        ui_state.set_tab(tab);
        ui_state.set_view_mode(view_mode);
        ui_state.set_dark_mode(dark_mode);
        ui_state.set_show_system(show_system);
        ui_state.set_sidebar_open(sidebar_open);
        ui_state.set_paused(paused);
        ui_state.quick_filter = quick_filter;
        ui_state.port_quick_filter = port_quick_filter;
        ui_state.set_process_sort(process_sort, process_sort_descending);
        ui_state.set_port_sort(port_sort, port_sort_descending);
        if !query.is_empty() {
            ui_state.set_query(&query);
        }
        ui_state.set_hotkey_label(hotkey_label);
        if select_first {
            ui_state.request_select_first();
        }

        let dib = DibBackbuffer::new(hwnd, client_w, client_h);

        // Phase 3 (Short borrow): Install session & render initial frame without holding lock across Win32 calls.
        enum CommitOutcome {
            AbortDestroy,
            Rendered(FrameStepResult, u64),
        }

        let commit = {
            let Ok(mut ctrl) = (unsafe { &*ctrl_ptr }).try_borrow_mut() else {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return;
            };
            ctrl.creating_window = false;
            if ctrl.quitting || ctrl.active_window.is_some() || unsafe { IsWindow(hwnd) == 0 } {
                CommitOutcome::AbortDestroy
            } else {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctrl_ptr as isize);
                }
                let generation = ctrl.next_generation;
                ctrl.next_generation = ctrl.next_generation.wrapping_add(1).max(1);
                let session = ActiveWindowSession {
                    hwnd,
                    generation,
                    dpi,
                    client_w,
                    client_h,
                    minimized: false,
                    focused: true,
                    tracking_mouse_leave: false,
                    buttons_down: 0,
                    releasing_capture: false,
                    pending_surrogate: None,
                    start_time: Instant::now(),
                    ctx,
                    ui_state,
                    renderer: SoftwareRenderer::new(),
                    dib,
                    pending_events: Vec::new(),
                    cursor_icon: egui::CursorIcon::Default,
                    needs_redraw: true,
                    last_dark_mode: dark_mode,
                };
                ctrl.active_window = Some(session);
                if from_tray {
                    ctrl.last_tray_show_at = Some(Instant::now());
                }
                if let Some(rt) = ctrl.runtime.as_ref() {
                    rt.wake_for_new_window();
                }
                ctrl.drain_collector();
                let ctrl_mut: &mut HostController = &mut ctrl;
                let res = {
                    let session_ref = ctrl_mut
                        .active_window
                        .as_mut()
                        .expect("active window present");
                    Self::render_session_frame(
                        session_ref,
                        ctrl_mut.latest_snapshot.as_deref(),
                        &mut ctrl_mut.pending_outcomes,
                        &mut ctrl_mut.pending_icons,
                        ctrl_mut.runtime.as_ref(),
                    )
                };
                CommitOutcome::Rendered(res, generation)
            }
        };

        let (res, generation) = match commit {
            CommitOutcome::AbortDestroy => {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    if IsWindow(hwnd) != 0 {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                return;
            }
            CommitOutcome::Rendered(r, g) => (r, g),
        };

        // Phase 4 (Unlocked): Apply clipboard/DWM/timer/signals and bring to foreground.
        Self::flush_clipboard(hwnd, &res.clipboard_copies);

        match res.signal {
            FrameSignal::Quit => Self::request_quit_unlocked(ctrl_ptr),
            FrameSignal::Hide => {
                let _ = Self::hide_to_tray_unlocked(ctrl_ptr, Some(hwnd), Some(generation));
            }
            FrameSignal::Continue => {
                Self::apply_post_frame_non_clipboard(hwnd, &res);
                if unsafe { IsWindow(hwnd) != 0 } {
                    bring_to_foreground(hwnd, was_maximized);
                    unsafe {
                        let _ = InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
            }
        }
    }

    fn hide_to_tray_unlocked(
        ctrl_ptr: *mut RefCell<HostController>,
        expected_hwnd: Option<HWND>,
        expected_gen: Option<u64>,
    ) -> bool {
        let session = {
            let Ok(mut ctrl) = (unsafe { &*ctrl_ptr }).try_borrow_mut() else {
                return false;
            };
            let matches = ctrl.active_window.as_ref().is_some_and(|s| {
                expected_hwnd.is_none_or(|h| s.hwnd == h)
                    && expected_gen.is_none_or(|g| s.generation == g)
            });
            if !matches {
                return false;
            }
            let Some(session) = ctrl.active_window.take() else {
                return false;
            };

            ctrl.prefs.capture_hwnd_geometry(session.hwnd);
            ctrl.prefs.save_from_session(&session);

            ctrl.latest_snapshot = None;
            ctrl.pending_outcomes.clear();
            ctrl.pending_outcomes.shrink_to_fit();
            ctrl.pending_icons.clear();
            ctrl.pending_icons.shrink_to_fit();
            if let Some(rt) = ctrl.runtime.as_ref() {
                rt.park();
                let _ = rt.drain_events();
            }
            session
        };

        // Unlocked teardown: clearing GWLP_USERDATA before DestroyWindow prevents re-entrant
        // messages during teardown from borrowing controller state.
        unsafe {
            let _ = ReleaseCapture();
            let _ = KillTimer(session.hwnd, TIMER_REPAINT_ID);
            SetWindowLongPtrW(session.hwnd, GWLP_USERDATA, 0);
            if IsWindow(session.hwnd) != 0 {
                let _ = DestroyWindow(session.hwnd);
            }
        }
        drop(session);
        trim_working_set();
        true
    }

    fn toggle_window_unlocked(ctrl_ptr: *mut RefCell<HostController>, from_tray_click: bool) {
        let dblclick_window = Duration::from_millis(
            unsafe { GetDoubleClickTime() }.clamp(250, 1500) as u64,
        );

        let decision = {
            let Ok(ctrl) = (unsafe { &*ctrl_ptr }).try_borrow() else {
                return;
            };
            if ctrl.quitting {
                ToggleDecision::Noop
            } else if let Some(session) = &ctrl.active_window {
                if from_tray_click
                    && ctrl
                        .last_tray_show_at
                        .is_some_and(|t| t.elapsed() < dblclick_window)
                {
                    ToggleDecision::BringToFront(session.hwnd)
                } else {
                    ToggleDecision::Hide(session.hwnd, session.generation)
                }
            } else {
                ToggleDecision::Show
            }
        };

        match decision {
            ToggleDecision::Noop => {}
            ToggleDecision::Show => Self::show_window_unlocked(ctrl_ptr, from_tray_click),
            ToggleDecision::Hide(hwnd, gen) => {
                let _ = Self::hide_to_tray_unlocked(ctrl_ptr, Some(hwnd), Some(gen));
            }
            ToggleDecision::BringToFront(hwnd) => {
                if unsafe { IsWindow(hwnd) != 0 } {
                    let zoomed = unsafe { IsZoomed(hwnd) != 0 };
                    bring_to_foreground(hwnd, zoomed);
                } else {
                    Self::show_window_unlocked(ctrl_ptr, from_tray_click);
                }
            }
        }
    }

    fn request_quit_unlocked(ctrl_ptr: *mut RefCell<HostController>) {
        let (tray_hwnd, session, mut runtime, was_menu_open, was_hotkey_registered) = {
            let Ok(mut ctrl) = (unsafe { &*ctrl_ptr }).try_borrow_mut() else {
                return;
            };
            if ctrl.quitting {
                return;
            }
            ctrl.quitting = true;
            let session = ctrl.active_window.take();
            let tray_hwnd = ctrl.tray_hwnd;
            ctrl.tray_hwnd = null_mut();
            let was_hotkey_registered = ctrl.hotkey_registered;
            ctrl.hotkey_registered = false;
            let runtime = ctrl.runtime.take();
            let was_menu_open = ctrl.menu_open;
            ctrl.latest_snapshot = None;
            ctrl.pending_outcomes.clear();
            ctrl.last_tray_show_at = None;
            (
                tray_hwnd,
                session,
                runtime,
                was_menu_open,
                was_hotkey_registered,
            )
        };

        if was_menu_open {
            unsafe {
                let _ = EndMenu();
            }
        }

        if !tray_hwnd.is_null() {
            remove_tray_icon(tray_hwnd);
            if was_hotkey_registered {
                unsafe {
                    let _ = UnregisterHotKey(tray_hwnd, HOTKEY_ID);
                }
            }
        }

        if let Some(session) = session {
            unsafe {
                let _ = ReleaseCapture();
                let _ = KillTimer(session.hwnd, TIMER_REPAINT_ID);
                SetWindowLongPtrW(session.hwnd, GWLP_USERDATA, 0);
                if IsWindow(session.hwnd) != 0 {
                    let _ = DestroyWindow(session.hwnd);
                }
            }
            drop(session);
        }

        if let Some(rt) = runtime.as_mut() {
            rt.shutdown_bounded(Duration::from_millis(400));
        }

        if !tray_hwnd.is_null() {
            unsafe {
                SetWindowLongPtrW(tray_hwnd, GWLP_USERDATA, 0);
                if IsWindow(tray_hwnd) != 0 {
                    let _ = DestroyWindow(tray_hwnd);
                }
            }
        }

        unsafe {
            PostQuitMessage(0);
        }
    }

    fn show_tray_menu_unlocked(ctrl_ptr: *mut RefCell<HostController>) {
        let (tray_hwnd, is_visible) = {
            let Ok(mut ctrl) = (unsafe { &*ctrl_ptr }).try_borrow_mut() else {
                return;
            };
            if ctrl.quitting || ctrl.menu_open || ctrl.tray_hwnd.is_null() {
                return;
            }
            ctrl.menu_open = true;
            let visible = ctrl
                .active_window
                .as_ref()
                .is_some_and(|s| unsafe { IsWindow(s.hwnd) != 0 });
            (ctrl.tray_hwnd, visible)
        };

        let cmd = unsafe {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                if let Ok(mut ctrl) = (&*ctrl_ptr).try_borrow_mut() {
                    ctrl.menu_open = false;
                }
                return;
            }
            if is_visible {
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    CMD_HIDE,
                    wide_null("隐藏 Dev Process Radar").as_ptr(),
                );
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    CMD_REFRESH,
                    wide_null("立即刷新").as_ptr(),
                );
            } else {
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    CMD_OPEN,
                    wide_null("打开 Dev Process Radar").as_ptr(),
                );
            }
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, null_mut());
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_QUIT,
                wide_null("退出 Dev Process Radar").as_ptr(),
            );

            // Standard Win32 pattern so clicking outside the popup menu dismisses it immediately.
            let _ = SetForegroundWindow(tray_hwnd);
            let cmd = TrackPopupMenuEx(
                hmenu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                tray_hwnd,
                null_mut(),
            );
            let _ = DestroyMenu(hmenu);
            if IsWindow(tray_hwnd) != 0 {
                let _ = PostMessageW(tray_hwnd, WM_NULL, 0, 0);
            }
            cmd as usize
        };

        let refresh_hwnd = {
            let Ok(mut ctrl) = (unsafe { &*ctrl_ptr }).try_borrow_mut() else {
                return;
            };
            ctrl.menu_open = false;
            if ctrl.quitting {
                return;
            }
            match cmd {
                CMD_REFRESH => {
                    if let Some(session) = ctrl.active_window.as_mut() {
                        if unsafe { IsWindow(session.hwnd) != 0 } {
                            session.needs_redraw = true;
                            let hwnd = session.hwnd;
                            if let Some(rt) = ctrl.runtime.as_ref() {
                                rt.refresh_now();
                            }
                            Some(hwnd)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };

        match cmd {
            CMD_OPEN => Self::show_window_unlocked(ctrl_ptr, false),
            CMD_HIDE => {
                let _ = Self::hide_to_tray_unlocked(ctrl_ptr, None, None);
            }
            CMD_REFRESH => {
                if let Some(hwnd) = refresh_hwnd {
                    if unsafe { IsWindow(hwnd) != 0 } {
                        unsafe {
                            let _ = InvalidateRect(hwnd, null_mut(), 0);
                        }
                    }
                }
            }
            CMD_QUIT => Self::request_quit_unlocked(ctrl_ptr),
            _ => {}
        }
    }

    fn flush_clipboard(hwnd: HWND, copies: &[String]) {
        if copies.is_empty() || unsafe { IsWindow(hwnd) == 0 } {
            return;
        }
        for text in copies {
            set_clipboard_text(hwnd, text);
        }
    }

    fn apply_post_frame_non_clipboard(hwnd: HWND, res: &FrameStepResult) {
        if unsafe { IsWindow(hwnd) == 0 } {
            return;
        }
        if let Some(dark_now) = res.dark_mode_changed {
            apply_dark_titlebar(hwnd, dark_now);
        }
        if unsafe { IsWindow(hwnd) == 0 } {
            return;
        }
        unsafe {
            match res.timer_action {
                TimerAction::Kill => {
                    let _ = KillTimer(hwnd, TIMER_REPAINT_ID);
                }
                TimerAction::SetMs(ms) => {
                    let _ = SetTimer(hwnd, TIMER_REPAINT_ID, ms, None);
                }
            }
        }
    }

    fn cleanup_on_exit(&mut self) {
        if let Some(session) = self.active_window.take() {
            unsafe {
                let _ = KillTimer(session.hwnd, TIMER_REPAINT_ID);
                SetWindowLongPtrW(session.hwnd, GWLP_USERDATA, 0);
                if IsWindow(session.hwnd) != 0 {
                    let _ = DestroyWindow(session.hwnd);
                }
            }
            drop(session);
        }
        if let Some(mut rt) = self.runtime.take() {
            rt.shutdown_bounded(Duration::from_millis(400));
        }
        if !self.tray_hwnd.is_null() {
            remove_tray_icon(self.tray_hwnd);
            let was_hotkey_registered = self.hotkey_registered;
            self.hotkey_registered = false;
            unsafe {
                if was_hotkey_registered {
                    let _ = UnregisterHotKey(self.tray_hwnd, HOTKEY_ID);
                }
                SetWindowLongPtrW(self.tray_hwnd, GWLP_USERDATA, 0);
                if IsWindow(self.tray_hwnd) != 0 {
                    let _ = DestroyWindow(self.tray_hwnd);
                }
            }
            self.tray_hwnd = null_mut();
        }
        if !self.tray_icon_small.is_null() {
            unsafe {
                DestroyIcon(self.tray_icon_small);
            }
            self.tray_icon_small = null_mut();
        }
        if !self.window_icon_big.is_null() {
            unsafe {
                DestroyIcon(self.window_icon_big);
            }
            self.window_icon_big = null_mut();
        }
    }

    fn drain_collector(&mut self) {
        let Some(rt) = self.runtime.as_ref() else {
            return;
        };
        let events = rt.drain_events();
        if let Some(snapshot) = events.snapshot {
            if self.active_window.is_some() {
                self.latest_snapshot = Some(snapshot);
            }
        }
        if !events.outcomes.is_empty() && self.active_window.is_some() {
            self.pending_outcomes.extend(events.outcomes);
        }
        if !events.icons.is_empty() && self.active_window.is_some() {
            self.pending_icons.extend(events.icons);
        }
    }

    fn render_active_window_step(&mut self, expected_hwnd: HWND) -> Option<FrameStepResult> {
        self.drain_collector();
        let session = self.active_window.as_mut()?;
        if session.hwnd != expected_hwnd {
            return None;
        }
        Some(Self::render_session_frame(
            session,
            self.latest_snapshot.as_deref(),
            &mut self.pending_outcomes,
            &mut self.pending_icons,
            self.runtime.as_ref(),
        ))
    }

    fn render_session_frame(
        session: &mut ActiveWindowSession,
        snapshot: Option<&SystemSnapshot>,
        pending_outcomes: &mut Vec<ActionOutcome>,
        pending_icons: &mut Vec<(String, Arc<ExtractedIcon>)>,
        runtime: Option<&CollectorRuntime>,
    ) -> FrameStepResult {
        if session.minimized || session.client_w == 0 || session.client_h == 0 {
            return FrameStepResult {
                signal: FrameSignal::Continue,
                dark_mode_changed: None,
                clipboard_copies: Vec::new(),
                timer_action: TimerAction::Kill,
            };
        }

        for outcome in pending_outcomes.drain(..) {
            session.ui_state.push_outcome(outcome);
        }
        for (key, icon) in pending_icons.drain(..) {
            session.ui_state.ingest_exe_icon(
                &session.ctx,
                key,
                icon.width,
                icon.height,
                &icon.rgba,
            );
        }

        let ppp = session.pixels_per_point();
        session.ctx.set_pixels_per_point(ppp);

        let logical_size = session.logical_size();
        let mut raw_input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, logical_size)),
            time: Some(session.start_time.elapsed().as_secs_f64()),
            modifiers: current_modifiers(),
            events: std::mem::take(&mut session.pending_events),
            focused: session.focused,
            ..Default::default()
        };
        if let Some(vp) = raw_input.viewports.get_mut(&egui::ViewportId::ROOT) {
            vp.native_pixels_per_point = Some(ppp);
            vp.focused = Some(session.focused);
        }

        let fallback_snap;
        let snap_ref = match snapshot {
            Some(s) => s,
            None => {
                fallback_snap = SystemSnapshot::default();
                &fallback_snap
            }
        };

        let mut frame_output = radar_ui::UiFrameOutput::default();
        let full_output = session.ctx.run(raw_input, |ctx| {
            frame_output = session.ui_state.show_frame(ctx, snap_ref);
        });

        let dark_now = session.ui_state.is_dark_mode();
        let dark_mode_changed = if dark_now != session.last_dark_mode {
            session.last_dark_mode = dark_now;
            Some(dark_now)
        } else {
            None
        };

        let mut clipboard_copies: Vec<String> = Vec::new();
        if let Some(rt) = runtime {
            rt.sync_paused(frame_output.paused);
            if frame_output.refresh_requested {
                rt.refresh_now();
            }
            for action in frame_output.actions {
                match action {
                    ActionRequest::RefreshNow => rt.refresh_now(),
                    ActionRequest::CopyText { text } => {
                        if !clipboard_copies.contains(&text) {
                            clipboard_copies.push(text);
                        }
                        session.ui_state.push_toast(true, "已复制到剪贴板");
                    }
                    other => rt.execute_action(other),
                }
            }
        } else {
            for action in frame_output.actions {
                if let ActionRequest::CopyText { text } = action {
                    if !clipboard_copies.contains(&text) {
                        clipboard_copies.push(text);
                    }
                    session.ui_state.push_toast(true, "已复制到剪贴板");
                }
            }
        }

        for cmd in &full_output.platform_output.commands {
            if let OutputCommand::CopyText(text) = cmd {
                if !clipboard_copies.contains(text) {
                    clipboard_copies.push(text.clone());
                }
            }
        }
        session.cursor_icon = full_output.platform_output.cursor_icon;

        session.renderer.update_textures(&full_output.textures_delta);
        let primitives = session.ctx.tessellate(full_output.shapes, ppp);
        let clear_rgba = session.ctx.style().visuals.panel_fill.to_array();

        session.ensure_dib();
        let w = session.client_w;
        let h = session.client_h;
        if let Some(dib) = session.dib.as_mut() {
            session.renderer.render(
                dib.pixels_mut(),
                w,
                h,
                ppp,
                clear_rgba,
                &primitives,
                PixelFormat::Bgra,
            );
        }
        session.needs_redraw = false;

        let timer_action = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(TimerAction::Kill, |vp_out| {
                let delay = vp_out.repaint_delay;
                if delay == Duration::MAX {
                    TimerAction::Kill
                } else {
                    let ms = delay.as_millis().clamp(16, 60_000) as u32;
                    TimerAction::SetMs(ms)
                }
            });

        let signal = if frame_output.quit_requested {
            FrameSignal::Quit
        } else if frame_output.hide_requested {
            FrameSignal::Hide
        } else {
            FrameSignal::Continue
        };

        FrameStepResult {
            signal,
            dark_mode_changed,
            clipboard_copies,
            timer_action,
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut RefCell<HostController>;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    match msg {
        WM_QUERYENDSESSION => return 1,
        WM_ENDSESSION => {
            if wparam != 0 {
                HostController::request_quit_unlocked(ptr);
            }
            return 0;
        }
        WM_NCDESTROY => {
            return unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            };
        }
        _ => {}
    }

    let taskbar_recreated = {
        let Ok(ctrl) = (unsafe { &*ptr }).try_borrow() else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        if ctrl.quitting {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        if ctrl.taskbar_created_msg != 0 && msg == ctrl.taskbar_created_msg {
            Some((ctrl.tray_hwnd, ctrl.tray_icon_small))
        } else {
            None
        }
    };

    if let Some((tray_hwnd, tray_icon_small)) = taskbar_recreated {
        add_tray_icon(tray_hwnd, tray_icon_small, "Dev Process Radar");
        return 0;
    }

    match msg {
        WM_APP_COLLECTOR_UPDATE => {
            let invalidate_hwnd = {
                let Ok(mut ctrl) = (unsafe { &*ptr }).try_borrow_mut() else {
                    return 0;
                };
                if let Some(session) = ctrl.active_window.as_ref() {
                    if unsafe { IsWindow(session.hwnd) != 0 } {
                        let target = session.hwnd;
                        if let Some(s) = ctrl.active_window.as_mut() {
                            s.needs_redraw = true;
                        }
                        Some(target)
                    } else {
                        ctrl.active_window = None;
                        ctrl.latest_snapshot = None;
                        ctrl.pending_outcomes.clear();
                        ctrl.pending_icons.clear();
                        ctrl.drain_collector();
                        None
                    }
                } else {
                    ctrl.drain_collector();
                    None
                }
            };
            if let Some(target_hwnd) = invalidate_hwnd {
                unsafe {
                    let _ = InvalidateRect(target_hwnd, null_mut(), 0);
                }
            }
            0
        }
        WM_HOTKEY if wparam as i32 == HOTKEY_ID => {
            let enabled = (unsafe { &*ptr })
                .try_borrow()
                .is_ok_and(|c| !c.quitting && c.hotkey_registered);
            if enabled {
                HostController::toggle_window_unlocked(ptr, false);
            }
            0
        }
        WM_TRAY_CALLBACK => {
            let mouse_msg = (lparam & 0xFFFF) as u32;
            match mouse_msg {
                WM_LBUTTONUP => HostController::toggle_window_unlocked(ptr, true),
                WM_LBUTTONDBLCLK => HostController::show_window_unlocked(ptr, true),
                WM_RBUTTONUP | WM_CONTEXTMENU => HostController::show_tray_menu_unlocked(ptr),
                _ => {}
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut RefCell<HostController>;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    match msg {
        WM_ERASEBKGND => return 1,
        WM_NCDESTROY => {
            return unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            };
        }
        WM_CLOSE => {
            if !HostController::hide_to_tray_unlocked(ptr, Some(hwnd), None)
                && unsafe { IsWindow(hwnd) != 0 }
            {
                unsafe {
                    let _ = KillTimer(hwnd, TIMER_REPAINT_ID);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = DestroyWindow(hwnd);
                }
            }
            return 0;
        }
        WM_DESTROY => {
            let orphan_session = {
                let Ok(mut ctrl) = (unsafe { &*ctrl_ref_or_null(ptr) }).try_borrow_mut() else {
                    return 0;
                };
                if ctrl
                    .active_window
                    .as_ref()
                    .is_some_and(|s| s.hwnd == hwnd)
                {
                    let s = ctrl.active_window.take();
                    if let Some(ref sess) = s {
                        ctrl.prefs.capture_hwnd_geometry(sess.hwnd);
                        ctrl.prefs.save_from_session(sess);
                    }
                    ctrl.latest_snapshot = None;
                    ctrl.pending_outcomes.clear();
                    ctrl.pending_icons.clear();
                    ctrl.pending_icons.shrink_to_fit();
                    if let Some(rt) = ctrl.runtime.as_ref() {
                        rt.park();
                    }
                    s
                } else {
                    None
                }
            };
            unsafe {
                let _ = KillTimer(hwnd, TIMER_REPAINT_ID);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            if let Some(session) = orphan_session {
                drop(session);
                trim_working_set();
            }
            return 0;
        }
        WM_PAINT => {
            let step_res = {
                if let Ok(mut ctrl) = (unsafe { &*ptr }).try_borrow_mut() {
                    if ctrl.quitting {
                        None
                    } else if ctrl
                        .active_window
                        .as_ref()
                        .is_some_and(|s| s.hwnd == hwnd && s.needs_redraw)
                    {
                        ctrl.render_active_window_step(hwnd)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };

            if let Some(res) = step_res {
                HostController::flush_clipboard(hwnd, &res.clipboard_copies);
                match res.signal {
                    FrameSignal::Quit => {
                        HostController::request_quit_unlocked(ptr);
                        return 0;
                    }
                    FrameSignal::Hide => {
                        if HostController::hide_to_tray_unlocked(ptr, Some(hwnd), None) {
                            return 0;
                        }
                    }
                    FrameSignal::Continue => {
                        HostController::apply_post_frame_non_clipboard(hwnd, &res);
                    }
                }
            }

            if unsafe { IsWindow(hwnd) == 0 } {
                return 0;
            }

            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                if !hdc.is_null() {
                    if let Ok(ctrl) = (&*ptr).try_borrow() {
                        if let Some(session) = ctrl
                            .active_window
                            .as_ref()
                            .filter(|s| s.hwnd == hwnd)
                        {
                            if let Some(dib) = session.dib.as_ref() {
                                let _ = BitBlt(
                                    hdc,
                                    0,
                                    0,
                                    dib.width as i32,
                                    dib.height as i32,
                                    dib.hdc_mem,
                                    0,
                                    0,
                                    SRCCOPY,
                                );
                            }
                        }
                    }
                }
                let _ = EndPaint(hwnd, &ps);
            }
            return 0;
        }
        WM_GETMINMAXINFO => {
            if lparam != 0 {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let scale = (dpi as f32 / 96.0).max(1.0);
                let mmi = unsafe { &mut *(lparam as *mut MINMAXINFO) };
                mmi.ptMinTrackSize.x = (MIN_WIDTH_PT as f32 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (MIN_HEIGHT_PT as f32 * scale).round() as i32;
            }
            return 0;
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xFFFF) as u32;
            {
                if let Ok(mut ctrl) = (unsafe { &*ptr }).try_borrow_mut() {
                    if !ctrl.quitting {
                        if let Some(session) = ctrl
                            .active_window
                            .as_mut()
                            .filter(|s| s.hwnd == hwnd)
                        {
                            session.dpi = new_dpi.max(96);
                            session.needs_redraw = true;
                        }
                    }
                }
            }
            if lparam != 0 {
                let suggested = unsafe { &*(lparam as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        null_mut(),
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            if unsafe { IsWindow(hwnd) != 0 } {
                unsafe {
                    let _ = InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            return 0;
        }
        WM_SETCURSOR => {
            if (lparam & 0xFFFF) == 1 {
                let icon = {
                    let Ok(ctrl) = (unsafe { &*ptr }).try_borrow() else {
                        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                    };
                    ctrl.active_window
                        .as_ref()
                        .filter(|s| s.hwnd == hwnd)
                        .map(|s| s.cursor_icon)
                };
                if let Some(icon) = icon {
                    set_win32_cursor(icon);
                    return 1;
                }
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        WM_TIMER if wparam == TIMER_REPAINT_ID => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_REPAINT_ID);
            }
            let invalidate = {
                let Ok(mut ctrl) = (unsafe { &*ptr }).try_borrow_mut() else {
                    return 0;
                };
                if let Some(session) = ctrl
                    .active_window
                    .as_mut()
                    .filter(|s| s.hwnd == hwnd && !s.minimized)
                {
                    session.needs_redraw = true;
                    true
                } else {
                    false
                }
            };
            if invalidate && unsafe { IsWindow(hwnd) != 0 } {
                unsafe {
                    let _ = InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            return 0;
        }
        _ => {}
    }

    // Read clipboard synchronously outside borrow if Ctrl+V might be needed.
    let pending_paste = if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && wparam as u16 == 0x56 {
        let modifiers = current_modifiers();
        if modifiers.ctrl && !modifiers.alt && !modifiers.shift && !win_key_down() {
            get_clipboard_text(hwnd)
        } else {
            None
        }
    } else {
        None
    };

    let mut request_invalidate = false;
    let mut capture_action = CaptureAction::None;
    let mut need_def_proc = false;
    let mut track_mouse_leave = false;

    {
        let Ok(mut ctrl) = (unsafe { &*ptr }).try_borrow_mut() else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        if ctrl.quitting {
            need_def_proc = true;
        } else {
            match msg {
                WM_SIZE => {
                    let w = (lparam & 0xFFFF) as usize;
                    let h = ((lparam >> 16) & 0xFFFF) as usize;
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        if wparam == SIZE_MINIMIZED as usize || w == 0 || h == 0 {
                            session.minimized = true;
                        } else {
                            session.minimized = false;
                            session.client_w = w;
                            session.client_h = h;
                            session.needs_redraw = true;
                            request_invalidate = true;
                        }
                    }
                }
                WM_SETFOCUS => {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        session.focused = true;
                        session.needs_redraw = true;
                        request_invalidate = true;
                    }
                }
                WM_KILLFOCUS => {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        session.focused = false;
                        session.needs_redraw = true;
                        request_invalidate = true;
                    }
                }
                WM_CAPTURECHANGED => {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        if session.releasing_capture {
                            // Normal ReleaseCapture after button-up: preserve hover/tooltip state.
                            session.releasing_capture = false;
                        } else {
                            // External capture loss (Alt+Tab / OS popup): release stuck buttons cleanly.
                            let modifiers = current_modifiers();
                            for (bit, btn) in [
                                (1u8, PointerButton::Primary),
                                (2u8, PointerButton::Secondary),
                                (4u8, PointerButton::Middle),
                                (8u8, PointerButton::Extra1),
                                (16u8, PointerButton::Extra2),
                            ] {
                                if (session.buttons_down & bit) != 0 {
                                    session.pending_events.push(Event::PointerButton {
                                        pos: Pos2::new(-1.0, -1.0),
                                        button: btn,
                                        pressed: false,
                                        modifiers,
                                    });
                                }
                            }
                            session.buttons_down = 0;
                            session.tracking_mouse_leave = false;
                            session.pending_events.push(Event::PointerGone);
                            session.needs_redraw = true;
                            request_invalidate = true;
                        }
                    }
                }
                WM_MOUSEMOVE => {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        if !session.tracking_mouse_leave {
                            track_mouse_leave = true;
                            session.tracking_mouse_leave = true;
                        }
                        let pos = pointer_pos_pt(lparam, session.pixels_per_point());
                        session.pending_events.push(Event::PointerMoved(pos));
                        session.needs_redraw = true;
                        request_invalidate = true;
                    }
                }
                WM_MOUSELEAVE => {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        session.tracking_mouse_leave = false;
                        session.pending_events.push(Event::PointerGone);
                        session.needs_redraw = true;
                        request_invalidate = true;
                    }
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    capture_action = queue_mouse_button(
                        ctrl.active_window.as_mut().filter(|s| s.hwnd == hwnd),
                        lparam,
                        PointerButton::Primary,
                        true,
                    );
                    request_invalidate = true;
                }
                WM_LBUTTONUP => {
                    capture_action = queue_mouse_button(
                        ctrl.active_window.as_mut().filter(|s| s.hwnd == hwnd),
                        lparam,
                        PointerButton::Primary,
                        false,
                    );
                    request_invalidate = true;
                }
                WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
                    capture_action = queue_mouse_button(
                        ctrl.active_window.as_mut().filter(|s| s.hwnd == hwnd),
                        lparam,
                        PointerButton::Secondary,
                        true,
                    );
                    request_invalidate = true;
                }
                WM_RBUTTONUP => {
                    capture_action = queue_mouse_button(
                        ctrl.active_window.as_mut().filter(|s| s.hwnd == hwnd),
                        lparam,
                        PointerButton::Secondary,
                        false,
                    );
                    request_invalidate = true;
                }
                WM_MBUTTONDOWN => {
                    capture_action = queue_mouse_button(
                        ctrl.active_window.as_mut().filter(|s| s.hwnd == hwnd),
                        lparam,
                        PointerButton::Middle,
                        true,
                    );
                    request_invalidate = true;
                }
                WM_MBUTTONUP => {
                    capture_action = queue_mouse_button(
                        ctrl.active_window.as_mut().filter(|s| s.hwnd == hwnd),
                        lparam,
                        PointerButton::Middle,
                        false,
                    );
                    request_invalidate = true;
                }
                WM_XBUTTONDOWN => {
                    let btn = if ((wparam >> 16) & 0xFFFF) == 1 {
                        PointerButton::Extra1
                    } else {
                        PointerButton::Extra2
                    };
                    capture_action = queue_mouse_button(
                        ctrl.active_window.as_mut().filter(|s| s.hwnd == hwnd),
                        lparam,
                        btn,
                        true,
                    );
                    request_invalidate = true;
                }
                WM_XBUTTONUP => {
                    let btn = if ((wparam >> 16) & 0xFFFF) == 1 {
                        PointerButton::Extra1
                    } else {
                        PointerButton::Extra2
                    };
                    capture_action = queue_mouse_button(
                        ctrl.active_window.as_mut().filter(|s| s.hwnd == hwnd),
                        lparam,
                        btn,
                        false,
                    );
                    request_invalidate = true;
                }
                WM_MOUSEWHEEL => {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        let notches = ((wparam >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                        tray::push_instant_wheel_events(
                            &mut session.pending_events,
                            Vec2::new(0.0, notches * tray::WHEEL_NOTCH_PT),
                            current_modifiers(),
                        );
                        session.needs_redraw = true;
                        request_invalidate = true;
                    }
                }
                WM_MOUSEHWHEEL => {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        let notches = ((wparam >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                        tray::push_instant_wheel_events(
                            &mut session.pending_events,
                            Vec2::new(-notches * tray::WHEEL_NOTCH_PT, 0.0),
                            current_modifiers(),
                        );
                        session.needs_redraw = true;
                        request_invalidate = true;
                    }
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let modifiers = current_modifiers();
                    let win_down = win_key_down();
                    let vk = wparam as u16;
                    let repeat = (lparam & (1 << 30)) != 0;
                    if !win_down {
                        if let Some(session) = ctrl
                            .active_window
                            .as_mut()
                            .filter(|s| s.hwnd == hwnd)
                        {
                            if modifiers.ctrl && !modifiers.alt && !modifiers.shift {
                                match vk {
                                    0x43 => session.pending_events.push(Event::Copy), // C
                                    0x58 => session.pending_events.push(Event::Cut),  // X
                                    0x56 => {
                                        if let Some(text) = pending_paste {
                                            session.pending_events.push(Event::Paste(text));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if let Some(key) = vk_to_egui_key(vk) {
                                session.pending_events.push(Event::Key {
                                    key,
                                    physical_key: None,
                                    pressed: true,
                                    repeat,
                                    modifiers,
                                });
                                session.needs_redraw = true;
                                request_invalidate = true;
                            }
                        }
                    }
                    if msg == WM_SYSKEYDOWN {
                        need_def_proc = true;
                    }
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    let modifiers = current_modifiers();
                    let vk = wparam as u16;
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        if let Some(key) = vk_to_egui_key(vk) {
                            session.pending_events.push(Event::Key {
                                key,
                                physical_key: None,
                                pressed: false,
                                repeat: false,
                                modifiers,
                            });
                            session.needs_redraw = true;
                            request_invalidate = true;
                        }
                    }
                    if msg == WM_SYSKEYUP {
                        need_def_proc = true;
                    }
                }
                WM_CHAR => {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        let code = wparam as u16;
                        if (0xD800..=0xDBFF).contains(&code) {
                            session.pending_surrogate = Some(code);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            if let Some(high) = session.pending_surrogate.take() {
                                let cp = 0x10000
                                    + (((high as u32 - 0xD800) << 10) | (code as u32 - 0xDC00));
                                if let Some(ch) = char::from_u32(cp) {
                                    session.pending_events.push(Event::Text(ch.to_string()));
                                    session.needs_redraw = true;
                                    request_invalidate = true;
                                }
                            }
                        } else {
                            session.pending_surrogate = None;
                            if code >= 0x20 && code != 0x7F {
                                if let Some(ch) = char::from_u32(code as u32) {
                                    let modifiers = current_modifiers();
                                    if (!modifiers.ctrl || modifiers.alt) && !win_key_down() {
                                        session.pending_events.push(Event::Text(ch.to_string()));
                                        session.needs_redraw = true;
                                        request_invalidate = true;
                                    }
                                }
                            }
                        }
                    }
                }
                WM_CONTEXTMENU => {
                    // Consume WM_CONTEXTMENU in client area (and Shift+F10 / Apps key where lparam == -1)
                    // so DefWindowProcW never opens the Win32 titlebar system menu over our UI;
                    // preserve native system menu on non-client titlebar right-click.
                    if lparam != -1 {
                        let sx = (lparam & 0xFFFF) as i16 as i32;
                        let sy = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                        let mut pt = POINT { x: sx, y: sy };
                        let mut crect = RECT::default();
                        let in_client = unsafe {
                            ScreenToClient(hwnd, &mut pt) != 0
                                && GetClientRect(hwnd, &mut crect) != 0
                        } && pt.x >= crect.left
                            && pt.x < crect.right
                            && pt.y >= crect.top
                            && pt.y < crect.bottom;
                        if !in_client {
                            need_def_proc = true;
                        }
                    }
                }
                _ => {
                    need_def_proc = true;
                }
            }
        }
    }

    // Execute Win32 calls outside any RefCell borrow so synchronous re-entrant messages
    // (WM_SYSCOMMAND -> WM_CLOSE, WM_CAPTURECHANGED, WM_SETFOCUS, etc.) never deadlock.
    if track_mouse_leave && unsafe { IsWindow(hwnd) != 0 } {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        let tracked = unsafe { TrackMouseEvent(&mut tme) != 0 };
        if !tracked {
            if let Ok(mut ctrl) = (unsafe { &*ptr }).try_borrow_mut() {
                if let Some(session) = ctrl
                    .active_window
                    .as_mut()
                    .filter(|s| s.hwnd == hwnd)
                {
                    session.tracking_mouse_leave = false;
                }
            }
        }
    }

    match capture_action {
        CaptureAction::None => {}
        CaptureAction::FocusAndCapture => {
            if unsafe { IsWindow(hwnd) != 0 } {
                unsafe {
                    SetFocus(hwnd);
                    SetCapture(hwnd);
                }
            }
        }
        CaptureAction::Release => {
            let released = unsafe { ReleaseCapture() != 0 };
            if !released {
                if let Ok(mut ctrl) = (unsafe { &*ptr }).try_borrow_mut() {
                    if let Some(session) = ctrl
                        .active_window
                        .as_mut()
                        .filter(|s| s.hwnd == hwnd)
                    {
                        session.releasing_capture = false;
                    }
                }
            }
        }
    }

    if request_invalidate && unsafe { IsWindow(hwnd) != 0 } {
        unsafe {
            let _ = InvalidateRect(hwnd, null_mut(), 0);
        }
    }

    if need_def_proc {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    } else {
        0
    }
}

#[inline]
unsafe fn ctrl_ref_or_null(ptr: *mut RefCell<HostController>) -> *const RefCell<HostController> {
    ptr as *const RefCell<HostController>
}

fn button_bit(button: PointerButton) -> u8 {
    match button {
        PointerButton::Primary => 1,
        PointerButton::Secondary => 2,
        PointerButton::Middle => 4,
        PointerButton::Extra1 => 8,
        PointerButton::Extra2 => 16,
    }
}

fn queue_mouse_button(
    session: Option<&mut ActiveWindowSession>,
    lparam: LPARAM,
    button: PointerButton,
    pressed: bool,
) -> CaptureAction {
    let Some(session) = session else {
        return CaptureAction::None;
    };
    let bit = button_bit(button);
    let pos = pointer_pos_pt(lparam, session.pixels_per_point());
    if pressed {
        session.pending_events.push(Event::PointerMoved(pos));
    }
    session.pending_events.push(Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: current_modifiers(),
    });
    session.needs_redraw = true;
    if pressed {
        session.buttons_down |= bit;
        session.releasing_capture = false;
        CaptureAction::FocusAndCapture
    } else {
        session.buttons_down &= !bit;
        if session.buttons_down == 0 {
            session.releasing_capture = true;
            CaptureAction::Release
        } else {
            CaptureAction::None
        }
    }
}

fn pointer_pos_pt(lparam: LPARAM, pixels_per_point: f32) -> Pos2 {
    let x_px = (lparam & 0xFFFF) as i16 as f32;
    let y_px = ((lparam >> 16) & 0xFFFF) as i16 as f32;
    Pos2::new(x_px / pixels_per_point, y_px / pixels_per_point)
}

fn win_key_down() -> bool {
    let down = |vk: u16| -> bool { unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 } };
    down(VK_LWIN) || down(VK_RWIN)
}

fn current_modifiers() -> Modifiers {
    let down = |vk: u16| -> bool { unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 } };
    let ctrl = down(VK_CONTROL);
    let shift = down(VK_SHIFT);
    let alt = down(VK_MENU);
    Modifiers {
        alt,
        ctrl,
        shift,
        mac_cmd: false,
        command: ctrl,
    }
}

fn vk_to_egui_key(vk: u16) -> Option<Key> {
    Some(match vk {
        VK_BACK => Key::Backspace,
        VK_TAB => Key::Tab,
        VK_RETURN => Key::Enter,
        VK_ESCAPE => Key::Escape,
        VK_SPACE => Key::Space,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_END => Key::End,
        VK_HOME => Key::Home,
        VK_LEFT => Key::ArrowLeft,
        VK_UP => Key::ArrowUp,
        VK_RIGHT => Key::ArrowRight,
        VK_DOWN => Key::ArrowDown,
        VK_INSERT => Key::Insert,
        VK_DELETE => Key::Delete,
        0x30 => Key::Num0,
        0x31 => Key::Num1,
        0x32 => Key::Num2,
        0x33 => Key::Num3,
        0x34 => Key::Num4,
        0x35 => Key::Num5,
        0x36 => Key::Num6,
        0x37 => Key::Num7,
        0x38 => Key::Num8,
        0x39 => Key::Num9,
        0x41 => Key::A,
        0x42 => Key::B,
        0x43 => Key::C,
        0x44 => Key::D,
        0x45 => Key::E,
        0x46 => Key::F,
        0x47 => Key::G,
        0x48 => Key::H,
        0x49 => Key::I,
        0x4A => Key::J,
        0x4B => Key::K,
        0x4C => Key::L,
        0x4D => Key::M,
        0x4E => Key::N,
        0x4F => Key::O,
        0x50 => Key::P,
        0x51 => Key::Q,
        0x52 => Key::R,
        0x53 => Key::S,
        0x54 => Key::T,
        0x55 => Key::U,
        0x56 => Key::V,
        0x57 => Key::W,
        0x58 => Key::X,
        0x59 => Key::Y,
        0x5A => Key::Z,
        VK_F1 => Key::F1,
        113 => Key::F2,
        114 => Key::F3,
        115 => Key::F4,
        116 => Key::F5,
        117 => Key::F6,
        118 => Key::F7,
        119 => Key::F8,
        120 => Key::F9,
        121 => Key::F10,
        122 => Key::F11,
        123 => Key::F12,
        VK_OEM_PLUS => Key::Equals,
        VK_OEM_MINUS => Key::Minus,
        VK_OEM_COMMA => Key::Comma,
        VK_OEM_PERIOD => Key::Period,
        VK_OEM_2 => Key::Slash,
        VK_OEM_4 => Key::OpenBracket,
        VK_OEM_6 => Key::CloseBracket,
        _ => return None,
    })
}

fn set_win32_cursor(icon: egui::CursorIcon) {
    let id = match icon {
        egui::CursorIcon::Text | egui::CursorIcon::VerticalText => IDC_IBEAM,
        egui::CursorIcon::PointingHand => IDC_HAND,
        egui::CursorIcon::ResizeHorizontal => IDC_SIZEWE,
        egui::CursorIcon::ResizeVertical => IDC_SIZENS,
        egui::CursorIcon::ResizeNwSe => IDC_SIZENWSE,
        egui::CursorIcon::ResizeNeSw => IDC_SIZENESW,
        egui::CursorIcon::AllScroll | egui::CursorIcon::Move | egui::CursorIcon::Grab | egui::CursorIcon::Grabbing => {
            IDC_SIZEALL
        }
        egui::CursorIcon::NotAllowed | egui::CursorIcon::NoDrop => IDC_NO,
        egui::CursorIcon::Wait | egui::CursorIcon::Progress => IDC_WAIT,
        egui::CursorIcon::Crosshair => IDC_CROSS,
        egui::CursorIcon::None => {
            unsafe {
                SetCursor(null_mut());
            }
            return;
        }
        _ => IDC_ARROW,
    };
    unsafe {
        let hcur: HCURSOR = LoadCursorW(null_mut(), id);
        if !hcur.is_null() {
            SetCursor(hcur);
        }
    }
}

fn bring_to_foreground(hwnd: HWND, maximized: bool) {
    unsafe {
        if maximized {
            ShowWindow(hwnd, SW_MAXIMIZE);
        } else if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        if SetForegroundWindow(hwnd) == 0 {
            let fg = GetForegroundWindow();
            let fg_tid = if fg.is_null() {
                0
            } else {
                GetWindowThreadProcessId(fg, null_mut())
            };
            let cur_tid = GetCurrentThreadId();
            if fg_tid != 0 && fg_tid != cur_tid {
                let _ = AttachThreadInput(cur_tid, fg_tid, 1);
                let _ = SetForegroundWindow(hwnd);
                let _ = BringWindowToTop(hwnd);
                SetFocus(hwnd);
                let _ = AttachThreadInput(cur_tid, fg_tid, 0);
            }
        }
        let _ = BringWindowToTop(hwnd);
    }
}

fn apply_dark_titlebar(hwnd: HWND, dark: bool) {
    let val: i32 = i32::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &val as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

fn trim_working_set() {
    unsafe {
        let proc_handle = GetCurrentProcess();
        let _ = SetProcessWorkingSetSizeEx(proc_handle, usize::MAX, usize::MAX, 0);
    }
}

fn initial_window_rect(ref_hwnd: HWND, saved: Option<RECT>) -> (i32, i32, i32, i32) {
    let dpi = unsafe { GetDpiForWindow(ref_hwnd) }.max(96);
    let scale = dpi as f32 / 96.0;
    let min_w = (MIN_WIDTH_PT as f32 * scale).round() as i32;
    let min_h = (MIN_HEIGHT_PT as f32 * scale).round() as i32;

    if let Some(r) = saved {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = unsafe {
            let hmon = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
            if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
                mi.rcWork
            } else {
                RECT {
                    left: 0,
                    top: 0,
                    right: 1600,
                    bottom: 1000,
                }
            }
        };
        let work_w = (work.right - work.left).max(1);
        let work_h = (work.bottom - work.top).max(1);
        let eff_min_w = min_w.min(work_w);
        let eff_min_h = min_h.min(work_h);
        let w = (r.right - r.left).clamp(eff_min_w, work_w);
        let h = (r.bottom - r.top).clamp(eff_min_h, work_h);
        let max_x = (work.right - w).max(work.left);
        let max_y = (work.bottom - h).max(work.top);
        let x = r.left.clamp(work.left, max_x);
        let y = r.top.clamp(work.top, max_y);
        return (x, y, w, h);
    }

    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = unsafe {
        let mut pt = POINT::default();
        let hmon = if GetCursorPos(&mut pt) != 0 {
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(ref_hwnd, MONITOR_DEFAULTTONEAREST)
        };
        if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1600,
                bottom: 1000,
            }
        }
    };

    let mut rc = RECT {
        left: 0,
        top: 0,
        right: (INITIAL_WIDTH_PT as f32 * scale).round() as i32,
        bottom: (INITIAL_HEIGHT_PT as f32 * scale).round() as i32,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rc, WS_OVERLAPPEDWINDOW, 0, WS_EX_APPWINDOW, dpi);
    }
    let work_w = (work.right - work.left).max(1);
    let work_h = (work.bottom - work.top).max(1);
    let w = tray::clamp_initial_window_size(rc.right - rc.left, min_w, work_w);
    let h = tray::clamp_initial_window_size(rc.bottom - rc.top, min_h, work_h);
    let x = work.left + (work_w - w) / 2;
    let y = work.top + (work_h - h) / 2;
    (x, y, w, h)
}

fn register_window_class(
    hinstance: HMODULE,
    class_name: &[u16],
    wnd_proc: windows_sys::Win32::UI::WindowsAndMessaging::WNDPROC,
    hicon: HICON,
) {
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: wnd_proc,
        hInstance: hinstance,
        hIcon: hicon,
        hIconSm: hicon,
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        lpszClassName: class_name.as_ptr(),
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

fn add_tray_icon(hwnd: HWND, hicon: HICON, tooltip: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: hicon,
        ..Default::default()
    };

    let encoded: Vec<u16> = tooltip.encode_utf16().collect();
    let max_copy = encoded.len().min(nid.szTip.len() - 1);
    nid.szTip[..max_copy].copy_from_slice(&encoded[..max_copy]);
    nid.szTip[max_copy] = 0;

    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn create_hicon_from_rgba(rgba: &[u8], size: u32) -> HICON {
    let px_count = (size as usize).saturating_mul(size as usize);
    if rgba.len() < px_count.saturating_mul(4) || size == 0 {
        return null_mut();
    }

    unsafe {
        let screen_dc = GetDC(null_mut());
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = null_mut();
        let hbm_color = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !screen_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
        }
        if hbm_color.is_null() || bits.is_null() {
            if !hbm_color.is_null() {
                DeleteObject(hbm_color as HGDIOBJ);
            }
            return null_mut();
        }

        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, px_count * 4);
        for (src_px, dst_px) in rgba[..px_count * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0.iter_mut())
        {
            dst_px[0] = src_px[2]; // B
            dst_px[1] = src_px[1]; // G
            dst_px[2] = src_px[0]; // R
            dst_px[3] = src_px[3]; // A
        }

        let hbm_mask = CreateBitmap(size as i32, size as i32, 1, 1, null_mut());
        if hbm_mask.is_null() {
            DeleteObject(hbm_color as HGDIOBJ);
            return null_mut();
        }

        let icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&icon_info);
        DeleteObject(hbm_color as HGDIOBJ);
        DeleteObject(hbm_mask as HGDIOBJ);
        hicon
    }
}

fn set_clipboard_text(hwnd: HWND, text: &str) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        let hmem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            return;
        }
        let locked = GlobalLock(hmem) as *mut u16;
        if locked.is_null() {
            let _ = GlobalFree(hmem);
            return;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), locked, wide.len());
        let _ = GlobalUnlock(hmem);

        if OpenClipboard(hwnd) == 0 {
            let _ = GlobalFree(hmem);
            return;
        }
        let _ = EmptyClipboard();
        if SetClipboardData(CF_UNICODETEXT_FMT, hmem as _).is_null() {
            let _ = GlobalFree(hmem);
        }
        let _ = CloseClipboard();
    }
}

fn get_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT_FMT);
        if handle.is_null() {
            let _ = CloseClipboard();
            return None;
        }
        let max_units = GlobalSize(handle as HGLOBAL) / std::mem::size_of::<u16>();
        let limit = max_units.min(65_536);
        let ptr = GlobalLock(handle as HGLOBAL) as *const u16;
        let result = if !ptr.is_null() && limit > 0 {
            let mut len = 0usize;
            while len < limit && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let s = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(handle as HGLOBAL);
            Some(s)
        } else {
            if !ptr.is_null() {
                let _ = GlobalUnlock(handle as HGLOBAL);
            }
            None
        };
        let _ = CloseClipboard();
        result
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// Keep unused imports clean across conditional builds.
const _: fn() = || {
    let _ = ClientToScreen;
};
