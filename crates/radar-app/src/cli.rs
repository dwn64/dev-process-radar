//! Zero-dependency command-line argument and global-hotkey parser for **Dev Process Radar**.

use std::fmt;
use std::path::PathBuf;

use radar_ui::{UiTab, ViewMode};

/// Default polling interval in milliseconds.
pub const DEFAULT_INTERVAL_MS: u64 = 1_500;
/// Minimum allowed polling interval in milliseconds.
pub const MIN_INTERVAL_MS: u64 = 500;
/// Maximum allowed polling interval in milliseconds.
pub const MAX_INTERVAL_MS: u64 = 10_000;
/// Default global toggle hotkey combo.
#[allow(dead_code)]
pub const DEFAULT_HOTKEY: &str = "Alt+Space";

/// Platform-independent key codes supported by `--hotkey`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyKey {
    Space,
    Letter(char),
    Digit(u8),
    Function(u8),
    Tab,
    Enter,
    Escape,
    Backquote,
    Minus,
    Equal,
    BracketLeft,
    BracketRight,
    Backslash,
    Semicolon,
    Quote,
    Comma,
    Period,
    Slash,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
}

impl HotkeyKey {
    /// Canonical human-friendly key label (e.g. `"Space"`, `"P"`, `"F12"`).
    pub fn display_label(self) -> String {
        match self {
            HotkeyKey::Space => "Space".to_string(),
            HotkeyKey::Letter(c) => c.to_ascii_uppercase().to_string(),
            HotkeyKey::Digit(d) => d.to_string(),
            HotkeyKey::Function(n) => format!("F{n}"),
            HotkeyKey::Tab => "Tab".to_string(),
            HotkeyKey::Enter => "Enter".to_string(),
            HotkeyKey::Escape => "Esc".to_string(),
            HotkeyKey::Backquote => "`".to_string(),
            HotkeyKey::Minus => "-".to_string(),
            HotkeyKey::Equal => "=".to_string(),
            HotkeyKey::BracketLeft => "[".to_string(),
            HotkeyKey::BracketRight => "]".to_string(),
            HotkeyKey::Backslash => "\\".to_string(),
            HotkeyKey::Semicolon => ";".to_string(),
            HotkeyKey::Quote => "'".to_string(),
            HotkeyKey::Comma => ",".to_string(),
            HotkeyKey::Period => ".".to_string(),
            HotkeyKey::Slash => "/".to_string(),
            HotkeyKey::ArrowUp => "Up".to_string(),
            HotkeyKey::ArrowDown => "Down".to_string(),
            HotkeyKey::ArrowLeft => "Left".to_string(),
            HotkeyKey::ArrowRight => "Right".to_string(),
            HotkeyKey::Home => "Home".to_string(),
            HotkeyKey::End => "End".to_string(),
            HotkeyKey::PageUp => "PageUp".to_string(),
            HotkeyKey::PageDown => "PageDown".to_string(),
            HotkeyKey::Insert => "Insert".to_string(),
            HotkeyKey::Delete => "Delete".to_string(),
        }
    }

    fn parse_token(token: &str) -> Option<Self> {
        let upper = token.trim().to_ascii_uppercase();
        if upper.len() == 1 {
            let b = upper.as_bytes()[0];
            if b.is_ascii_uppercase() {
                return Some(HotkeyKey::Letter(b as char));
            }
            if b.is_ascii_digit() {
                return Some(HotkeyKey::Digit(b - b'0'));
            }
        }
        if let Some(rest) = upper.strip_prefix("KEY") {
            if rest.len() == 1 && rest.as_bytes()[0].is_ascii_uppercase() {
                return Some(HotkeyKey::Letter(rest.as_bytes()[0] as char));
            }
        }
        if let Some(rest) = upper.strip_prefix("DIGIT") {
            if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() {
                return Some(HotkeyKey::Digit(rest.as_bytes()[0] - b'0'));
            }
        }
        if let Some(rest) = upper.strip_prefix('F') {
            if let Ok(num) = rest.parse::<u8>() {
                if (1..=24).contains(&num) {
                    return Some(HotkeyKey::Function(num));
                }
            }
        }

        match upper.as_str() {
            "SPACE" | "SPACEBAR" => Some(HotkeyKey::Space),
            "TAB" => Some(HotkeyKey::Tab),
            "ENTER" | "RETURN" => Some(HotkeyKey::Enter),
            "ESC" | "ESCAPE" => Some(HotkeyKey::Escape),
            "BACKQUOTE" | "GRAVE" | "`" | "~" => Some(HotkeyKey::Backquote),
            "MINUS" | "-" => Some(HotkeyKey::Minus),
            "EQUAL" | "EQUALS" | "=" => Some(HotkeyKey::Equal),
            "BRACKETLEFT" | "[" => Some(HotkeyKey::BracketLeft),
            "BRACKETRIGHT" | "]" => Some(HotkeyKey::BracketRight),
            "BACKSLASH" | "\\" => Some(HotkeyKey::Backslash),
            "SEMICOLON" | ";" => Some(HotkeyKey::Semicolon),
            "QUOTE" | "'" => Some(HotkeyKey::Quote),
            "COMMA" | "," => Some(HotkeyKey::Comma),
            "PERIOD" | "." => Some(HotkeyKey::Period),
            "SLASH" | "/" => Some(HotkeyKey::Slash),
            "UP" | "ARROWUP" => Some(HotkeyKey::ArrowUp),
            "DOWN" | "ARROWDOWN" => Some(HotkeyKey::ArrowDown),
            "LEFT" | "ARROWLEFT" => Some(HotkeyKey::ArrowLeft),
            "RIGHT" | "ARROWRIGHT" => Some(HotkeyKey::ArrowRight),
            "HOME" => Some(HotkeyKey::Home),
            "END" => Some(HotkeyKey::End),
            "PAGEUP" | "PGUP" => Some(HotkeyKey::PageUp),
            "PAGEDOWN" | "PGDN" => Some(HotkeyKey::PageDown),
            "INSERT" | "INS" => Some(HotkeyKey::Insert),
            "DELETE" | "DEL" => Some(HotkeyKey::Delete),
            _ => None,
        }
    }
}

/// Parsed global hotkey specification (e.g. `Alt+Space`, `Ctrl+Shift+Space`, `Alt+Shift+P`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeySpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub key: HotkeyKey,
}

impl Default for HotkeySpec {
    fn default() -> Self {
        Self {
            ctrl: false,
            alt: true,
            shift: false,
            meta: false,
            key: HotkeyKey::Space,
        }
    }
}

impl HotkeySpec {
    /// Parse a hotkey string such as `"Alt+Space"`, `"Ctrl+Shift+Space"`,
    /// `"Alt+Shift+P"`, or `"Ctrl+Alt+R"`.
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("hotkey cannot be empty".to_string());
        }

        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut meta = false;
        let mut key: Option<HotkeyKey> = None;

        for raw_token in trimmed.split('+') {
            let token = raw_token.trim();
            if token.is_empty() {
                return Err(format!("invalid hotkey '{input}': empty token around '+'"));
            }

            match token.to_ascii_uppercase().as_str() {
                "CTRL" | "CONTROL" => ctrl = true,
                "ALT" | "OPTION" => alt = true,
                "SHIFT" => shift = true,
                "WIN" | "SUPER" | "META" | "CMD" | "COMMAND" => meta = true,
                _ => {
                    if key.is_some() {
                        return Err(format!(
                            "invalid hotkey '{input}': multiple main keys specified"
                        ));
                    }
                    let parsed = HotkeyKey::parse_token(token).ok_or_else(|| {
                        format!("invalid hotkey '{input}': unrecognized key '{token}'")
                    })?;
                    key = Some(parsed);
                }
            }
        }

        let Some(key) = key else {
            return Err(format!("invalid hotkey '{input}': missing main key"));
        };

        let has_modifier = ctrl || alt || shift || meta;
        if !has_modifier && !matches!(key, HotkeyKey::Function(_)) {
            return Err(format!(
                "invalid hotkey '{input}': global hotkey must include at least one modifier (Ctrl, Alt, Shift, or Win)"
            ));
        }

        Ok(Self {
            ctrl,
            alt,
            shift,
            meta,
            key,
        })
    }

    /// Canonical display string (e.g. `"Alt+Space"`, `"Ctrl+Shift+Space"`).
    pub fn display_label(&self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.meta {
            parts.push("Win".to_string());
        }
        parts.push(self.key.display_label());
        parts.join("+")
    }
}

impl fmt::Display for HotkeySpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_label())
    }
}

/// Parsed command-line options for `radar-app`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOptions {
    pub demo: bool,
    pub start_hidden: bool,
    pub hotkey: HotkeySpec,
    pub interval_ms: u64,
    pub initial_tab: UiTab,
    pub dark_mode: bool,
    pub show_system: bool,
    pub select_first: bool,
    pub initial_view: ViewMode,
    pub wsl_stopped: bool,
    pub query: Option<String>,
    pub screenshot_path: Option<PathBuf>,
    pub help_requested: bool,
}

impl Default for CliOptions {
    fn default() -> Self {
        Self {
            demo: false,
            start_hidden: false,
            hotkey: HotkeySpec::default(),
            interval_ms: DEFAULT_INTERVAL_MS,
            initial_tab: UiTab::Processes,
            dark_mode: true,
            show_system: false,
            select_first: false,
            initial_view: ViewMode::FlatList,
            wsl_stopped: false,
            query: None,
            screenshot_path: None,
            help_requested: false,
        }
    }
}

impl CliOptions {
    /// Parse options from `std::env::args()`.
    pub fn from_env() -> Result<Self, String> {
        Self::parse_args(std::env::args().skip(1))
    }

    /// Parse options from an iterator of CLI arguments (excluding argv[0]).
    pub fn parse_args<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut opts = Self::default();
        let mut iter = args.into_iter().map(|s| s.as_ref().to_string());

        while let Some(arg) = iter.next() {
            let (flag, inline_val) = match arg.split_once('=') {
                Some((f, v)) => (f, Some(v.to_string())),
                None => (arg.as_str(), None),
            };

            let mut take_value = |flag_name: &str| -> Result<String, String> {
                if let Some(v) = inline_val.clone() {
                    if v.is_empty() {
                        return Err(format!("option '{flag_name}' requires a non-empty value"));
                    }
                    Ok(v)
                } else {
                    iter.next()
                        .ok_or_else(|| format!("option '{flag_name}' requires a value"))
                }
            };

            match flag {
                "-h" | "--help" => {
                    opts.help_requested = true;
                }
                "--demo" => {
                    reject_inline_value(flag, &inline_val)?;
                    opts.demo = true;
                }
                "--start-hidden" => {
                    reject_inline_value(flag, &inline_val)?;
                    opts.start_hidden = true;
                }
                "--show-system" => {
                    reject_inline_value(flag, &inline_val)?;
                    opts.show_system = true;
                }
                "--select-first" => {
                    reject_inline_value(flag, &inline_val)?;
                    opts.select_first = true;
                }
                "--wsl-stopped" => {
                    reject_inline_value(flag, &inline_val)?;
                    opts.wsl_stopped = true;
                }
                "--hotkey" => {
                    let val = take_value(flag)?;
                    opts.hotkey = HotkeySpec::parse(&val)?;
                }
                "--interval-ms" => {
                    let val = take_value(flag)?;
                    let parsed = val.parse::<u64>().map_err(|_| {
                        format!("invalid --interval-ms value '{val}': expected integer milliseconds")
                    })?;
                    opts.interval_ms = parsed.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
                }
                "--tab" => {
                    let val = take_value(flag)?;
                    opts.initial_tab = parse_tab(&val)?;
                }
                "--theme" => {
                    let val = take_value(flag)?;
                    opts.dark_mode = parse_theme(&val)?;
                }
                "--view" => {
                    let val = take_value(flag)?;
                    opts.initial_view = parse_view(&val)?;
                }
                "--query" => {
                    let val = take_value(flag)?;
                    opts.query = Some(val);
                }
                "--screenshot" => {
                    let val = take_value(flag)?;
                    opts.screenshot_path = Some(PathBuf::from(val));
                }
                other => {
                    return Err(format!("unrecognized argument: '{other}'"));
                }
            }
        }

        Ok(opts)
    }

    /// True if the app should run using `DemoDataProvider` (explicit `--demo` or non-Windows host).
    pub fn use_demo_backend(&self) -> bool {
        self.demo || !cfg!(windows)
    }

    /// Human-readable CLI help text.
    pub fn usage_text() -> &'static str {
        "\
Dev Process Radar — Developer-first process, port, and WSL2 monitor

USAGE:
    radar-app [OPTIONS]

OPTIONS:
    --demo                     Use interactive demo data (auto-enabled on non-Windows hosts)
    --start-hidden             Start minimized/hidden in the Windows system tray
    --hotkey <COMBO>           Global toggle shortcut (default: Alt+Space)
                               Examples: Alt+Space, Ctrl+Shift+Space, Alt+Shift+P, Ctrl+Alt+R
    --interval-ms <MS>         Background polling interval in ms (default: 1500, range: 500..=10000)
    --tab <processes|ports|wsl>
                               Initial active tab (default: processes)
    --theme <dark|light>       Initial color theme (default: dark)
    --view <flat|tree>         Initial Processes tab layout (default: flat)
    --show-system              Start with Smart System Filter disabled (show OS processes)
    --select-first             Auto-select the first visible process to open the inspector
    --query <TEXT>             Pre-populate the search bar query
    --wsl-stopped              Simulate WSL stopped / zero-wake state in demo mode
    --screenshot <PATH.PNG>    Render settled UI frame to PNG and exit cleanly
    -h, --help                 Print this help message"
    }
}

fn reject_inline_value(flag: &str, inline_val: &Option<String>) -> Result<(), String> {
    if let Some(val) = inline_val {
        return Err(format!(
            "flag '{flag}' does not accept a value (got '={val}')"
        ));
    }
    Ok(())
}

fn parse_tab(raw: &str) -> Result<UiTab, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "processes" | "process" | "proc" | "procs" => Ok(UiTab::Processes),
        "ports" | "port" => Ok(UiTab::Ports),
        "wsl" | "containers" | "wsl-containers" | "wsl_containers" => Ok(UiTab::WslAndContainers),
        _ => Err(format!(
            "invalid --tab value '{raw}': expected processes, ports, or wsl"
        )),
    }
}

fn parse_theme(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "dark" => Ok(true),
        "light" => Ok(false),
        _ => Err(format!(
            "invalid --theme value '{raw}': expected dark or light"
        )),
    }
}

fn parse_view(raw: &str) -> Result<ViewMode, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "flat" | "list" => Ok(ViewMode::FlatList),
        "tree" => Ok(ViewMode::ProcessTree),
        _ => Err(format!(
            "invalid --view value '{raw}': expected flat or tree"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_when_empty() {
        let opts = CliOptions::parse_args(Vec::<&str>::new()).expect("default parse");
        assert!(!opts.demo);
        assert!(!opts.start_hidden);
        assert_eq!(opts.hotkey, HotkeySpec::default());
        assert_eq!(opts.hotkey.display_label(), DEFAULT_HOTKEY);
        assert_eq!(opts.interval_ms, DEFAULT_INTERVAL_MS);
        assert_eq!(opts.initial_tab, UiTab::Processes);
        assert!(opts.dark_mode);
        assert!(!opts.show_system);
        assert!(!opts.select_first);
        assert_eq!(opts.initial_view, ViewMode::FlatList);
        assert!(!opts.wsl_stopped);
        assert!(opts.screenshot_path.is_none());
        assert!(!opts.help_requested);
    }

    #[test]
    fn parses_all_cli_flags_and_clamps_interval() {
        let opts = CliOptions::parse_args([
            "--demo",
            "--start-hidden",
            "--hotkey",
            "Ctrl+Shift+Space",
            "--interval-ms",
            "250",
            "--tab",
            "ports",
            "--theme=light",
            "--show-system",
            "--select-first",
            "--view",
            "tree",
            "--wsl-stopped",
            "--query",
            ":3000",
            "--screenshot=/tmp/radar.png",
        ])
        .expect("parse full flag set");

        assert!(opts.demo);
        assert!(opts.start_hidden);
        assert_eq!(opts.hotkey.display_label(), "Ctrl+Shift+Space");
        assert!(opts.hotkey.ctrl && opts.hotkey.shift && !opts.hotkey.alt);
        assert_eq!(opts.hotkey.key, HotkeyKey::Space);
        assert_eq!(opts.interval_ms, MIN_INTERVAL_MS);
        assert_eq!(opts.initial_tab, UiTab::Ports);
        assert!(!opts.dark_mode);
        assert!(opts.show_system);
        assert!(opts.select_first);
        assert_eq!(opts.initial_view, ViewMode::ProcessTree);
        assert!(opts.wsl_stopped);
        assert_eq!(opts.query.as_deref(), Some(":3000"));
        assert_eq!(opts.screenshot_path, Some(PathBuf::from("/tmp/radar.png")));

        let upper = CliOptions::parse_args(["--interval-ms", "999999", "--tab", "wsl"])
            .expect("clamp upper bound");
        assert_eq!(upper.interval_ms, MAX_INTERVAL_MS);
        assert_eq!(upper.initial_tab, UiTab::WslAndContainers);
    }

    #[test]
    fn parses_hotkey_combos_and_rejects_invalid_ones() {
        let alt_space = HotkeySpec::parse("Alt+Space").expect("Alt+Space");
        assert!(alt_space.alt && !alt_space.ctrl && !alt_space.shift && !alt_space.meta);
        assert_eq!(alt_space.key, HotkeyKey::Space);
        assert_eq!(alt_space.display_label(), "Alt+Space");

        let alt_shift_p = HotkeySpec::parse(" alt + shift + p ").expect("Alt+Shift+P");
        assert!(alt_shift_p.alt && alt_shift_p.shift);
        assert_eq!(alt_shift_p.key, HotkeyKey::Letter('P'));
        assert_eq!(alt_shift_p.display_label(), "Alt+Shift+P");

        let ctrl_alt_r = HotkeySpec::parse("Control+Alt+KeyR").expect("Ctrl+Alt+R");
        assert!(ctrl_alt_r.ctrl && ctrl_alt_r.alt);
        assert_eq!(ctrl_alt_r.key, HotkeyKey::Letter('R'));
        assert_eq!(ctrl_alt_r.display_label(), "Ctrl+Alt+R");

        let fn_key = HotkeySpec::parse("F12").expect("F12");
        assert_eq!(fn_key.key, HotkeyKey::Function(12));
        assert_eq!(fn_key.display_label(), "F12");

        assert!(HotkeySpec::parse("").is_err());
        assert!(HotkeySpec::parse("Alt+").is_err());
        assert!(HotkeySpec::parse("Ctrl+Alt").is_err());
        assert!(HotkeySpec::parse("P").is_err());
        assert!(HotkeySpec::parse("Ctrl+A+B").is_err());
        assert!(HotkeySpec::parse("Ctrl+NotAKey").is_err());
    }

    #[test]
    fn rejects_invalid_cli_flags() {
        assert!(CliOptions::parse_args(["--unknown-flag"]).is_err());
        assert!(CliOptions::parse_args(["--tab", "invalid"]).is_err());
        assert!(CliOptions::parse_args(["--theme", "sepia"]).is_err());
        assert!(CliOptions::parse_args(["--view", "grid"]).is_err());
        assert!(CliOptions::parse_args(["--interval-ms", "abc"]).is_err());
        assert!(CliOptions::parse_args(["--screenshot"]).is_err());
        assert!(CliOptions::parse_args(["--demo=true"]).is_err());
    }
}
