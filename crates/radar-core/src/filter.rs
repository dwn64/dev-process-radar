//! Smart OS noise filtering and Raycast-style fuzzy search across processes and containers.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::model::{DevCategory, ProcessInfo, ProcessOrigin, TrustStatus};
use crate::wsl::ContainerInfo;

/// Validate and normalize an absolute Windows drive path (`<drive>:\...`), rejecting relative
/// paths, UNC paths, empty segments, and `.` / `..` traversal components.
fn normalize_absolute_drive_path(path: &str, trim_trailing_slash: bool) -> Option<String> {
    let mut norm = path
        .trim()
        .trim_start_matches(r"\\?\")
        .trim_start_matches(r"\??\")
        .replace('/', "\\")
        .to_ascii_lowercase();
    if trim_trailing_slash {
        while norm.len() > 3 && norm.ends_with('\\') {
            norm.pop();
        }
    }
    let bytes = norm.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return None;
    }
    let rest = &norm[3..];
    if rest.is_empty() {
        if trim_trailing_slash {
            return Some(norm);
        }
        return None;
    }
    if rest
        .split('\\')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return None;
    }
    Some(norm)
}

/// Strictly check whether `exe_path` resides directly inside an inbox Windows OS directory.
///
/// Rejects relative paths, UNC paths, traversal segments (`.` / `..`), and arbitrary user paths
/// that merely contain substrings like `\windows\system32\`.
pub fn is_windows_system_exe_path(
    exe_path: &str,
    system_root: Option<&str>,
    include_edge_webview: bool,
) -> bool {
    let Some(norm) = normalize_absolute_drive_path(exe_path, false) else {
        return false;
    };

    let root_clean = match system_root {
        Some(root) => {
            let Some(clean) = normalize_absolute_drive_path(root, true) else {
                return false;
            };
            clean.trim_end_matches('\\').to_string()
        }
        None => format!(r"{}\windows", &norm[..2]),
    };

    const ROOT_SUBDIRS: &[&str] = &[
        r"\system32\",
        r"\syswow64\",
        r"\systemapps\",
        r"\winsxs\",
        r"\servicing\",
        r"\immersivecontrolpanel\",
    ];
    if ROOT_SUBDIRS
        .iter()
        .any(|sub| norm.starts_with(&format!("{root_clean}{sub}")))
    {
        return true;
    }
    if norm == format!(r"{root_clean}\explorer.exe") {
        return true;
    }

    let sys_drive = &root_clean[..2];
    if norm.starts_with(&format!(r"{sys_drive}\programdata\microsoft\windows defender\"))
        || norm.starts_with(&format!(r"{sys_drive}\program files\windows defender\"))
    {
        return true;
    }

    if include_edge_webview
        && norm.starts_with(&format!(
            r"{sys_drive}\program files (x86)\microsoft\edgewebview\"
        ))
    {
        return true;
    }

    false
}

/// Filter processes by execution environment.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OriginFilter {
    #[default]
    All,
    WindowsOnly,
    WslOnly,
    Distro(String),
}

/// Primary sort ordering for the filtered process list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortColumn {
    /// Relevance score when searching, otherwise listening ports + CPU/memory prominence.
    #[default]
    Relevance,
    Cpu,
    Memory,
    Port,
    Name,
    Pid,
}

/// Query and toggle parameters for [`filter_processes`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterOptions {
    pub query: String,
    /// When `false` (default), OS system noise (`System32`, `SysWOW64`, `SystemApps`,
    /// Microsoft-signed system services, Linux kernel threads/systemd) is hidden.
    pub show_system: bool,
    /// When `true`, only show processes that bind at least one listening port.
    pub only_with_ports: bool,
    pub origin: OriginFilter,
    pub category: Option<DevCategory>,
    pub sort_by: SortColumn,
    pub sort_descending: bool,
}

impl Default for FilterOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            show_system: false,
            only_with_ports: false,
            origin: OriginFilter::All,
            category: None,
            sort_by: SortColumn::Relevance,
            sort_descending: true,
        }
    }
}

/// Which field(s) matched a search query (useful for UI highlighting).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchField {
    Port,
    Pid,
    Title,
    Badge,
    Project,
    Name,
    Cmdline,
    Cwd,
    Origin,
}

/// A process that passed [`filter_processes`], paired with its search score.
#[derive(Debug, Clone)]
pub struct FilteredProcess<'a> {
    pub process: &'a ProcessInfo,
    pub score: i32,
    pub matched_field: Option<MatchField>,
}

/// Returns `true` if the process is the Windows WSL2 VM or host process (`vmmem`, `vmmemWSL`,
/// or `wslhost.exe`). Used by the zero-wake WSL detector before ever invoking `wsl.exe`.
pub fn is_wsl_vm_process(proc: &ProcessInfo) -> bool {
    if !proc.origin.is_windows() {
        return false;
    }
    let lower = proc.name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    matches!(stem, "vmmem" | "vmmemwsl" | "wslhost")
}

/// Smart system-noise classifier.
///
/// Hides Windows `System32`, `SysWOW64`, `SystemApps`, `WinSxS`, Windows Defender,
/// core Windows kernel/service processes, Microsoft-signed non-dev background services,
/// and Linux kernel threads / `systemd` / WSL `/init` plumbing unless `show_system = true`.
pub fn is_system_noise(proc: &ProcessInfo) -> bool {
    if proc.is_system {
        return true;
    }

    match &proc.origin {
        ProcessOrigin::Windows => is_windows_system_noise(proc),
        ProcessOrigin::Wsl(_) => is_linux_system_noise(proc),
    }
}

fn is_windows_system_noise(proc: &ProcessInfo) -> bool {
    if proc.pid == 0 || proc.pid == 4 {
        return true;
    }

    let lower_name = proc.name.to_ascii_lowercase();
    const WINDOWS_CORE_NOISE: &[&str] = &[
        "system",
        "system idle process",
        "registry",
        "memory compression",
        "secure system",
        "smss.exe",
        "csrss.exe",
        "wininit.exe",
        "services.exe",
        "lsass.exe",
        "lsaiso.exe",
        "winlogon.exe",
        "svchost.exe",
        "dwm.exe",
        "fontdrvhost.exe",
        "sihost.exe",
        "taskhostw.exe",
        "ctfmon.exe",
        "conhost.exe",
        "runtimebroker.exe",
        "dllhost.exe",
        "wmiprvse.exe",
        "spoolsv.exe",
        "audiodg.exe",
        "searchhost.exe",
        "searchindexer.exe",
        "searchprotocolhost.exe",
        "searchfilterhost.exe",
        "startmenuexperiencehost.exe",
        "shellexperiencehost.exe",
        "textinputhost.exe",
        "applicationframehost.exe",
        "lockapp.exe",
        "msmpeng.exe",
        "nissrv.exe",
        "securityhealthservice.exe",
        "securityhealthsystray.exe",
        "smartscreen.exe",
        "trustedinstaller.exe",
        "tiworker.exe",
        "wuauclt.exe",
        "usoclient.exe",
        "mousocoreworker.exe",
        "explorer.exe",
        "dashost.exe",
        "backgroundtaskhost.exe",
        "compkgsrv.exe",
        "phoneexperiencehost.exe",
        "widgets.exe",
        "widgetservice.exe",
        "aggregatorhost.exe",
        "werfault.exe",
        "sppsvc.exe",
        "sgrmbroker.exe",
    ];
    if WINDOWS_CORE_NOISE.contains(&lower_name.as_str()) {
        return true;
    }

    if let Some(path) = &proc.exe_path {
        if is_windows_system_exe_path(path, None, true) {
            return true;
        }
    }

    // Microsoft-signed background processes that are NOT developer tools and NOT listening
    // on a non-privileged dev port (keeps VS Code, Windows Terminal, dotnet, PowerShell 7,
    // and dev servers visible while hiding OS helpers).
    let has_dev_port = proc.ports.iter().any(|p| p.port >= 1024);
    if proc.trust == TrustStatus::MicrosoftSigned && !proc.dev.is_dev_process && !has_dev_port {
        return true;
    }

    if proc.trust == TrustStatus::Protected && !proc.dev.is_dev_process {
        return true;
    }

    false
}

fn is_linux_system_noise(proc: &ProcessInfo) -> bool {
    // PID 1 (init/systemd), PID 2 (kthreadd), and kernel threads (ppid == 2 or `[name]`)
    if proc.pid <= 2 || proc.ppid == 2 {
        return true;
    }
    if proc.name.starts_with('[') && proc.name.ends_with(']') {
        return true;
    }

    let lower = proc.name.to_ascii_lowercase();
    if lower == "init"
        || lower == "systemd"
        || lower.starts_with("systemd-")
        || lower == "radar-wsl-agent"
        || matches!(
            lower.as_str(),
            "dbus-daemon"
                | "agetty"
                | "login"
                | "cron"
                | "rsyslogd"
                | "udevd"
                | "snapd"
                | "unattended-upgr"
                | "networkd-dispat"
                | "polkitd"
                | "wpa_supplicant"
                | "plan9"
        )
    {
        return true;
    }

    if let Some(exe) = &proc.exe_path {
        if exe == "/init" || exe.starts_with("/lib/systemd/") || exe.starts_with("/usr/lib/systemd/")
        {
            return true;
        }
    }

    false
}

/// Case-insensitive fuzzy subsequence scorer tuned for developer command palettes.
///
/// Returns `Some(score)` where higher is better, or `None` if `needle` is not a subsequence of `haystack`.
pub fn fuzzy_score(needle: &str, haystack: &str) -> Option<i32> {
    let needle_trimmed = needle.trim();
    if needle_trimmed.is_empty() {
        return Some(0);
    }
    if haystack.is_empty() {
        return None;
    }

    let n_chars: Vec<char> = needle_trimmed
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let h_orig: Vec<char> = haystack.chars().collect();
    let h_lower: Vec<char> = h_orig.iter().map(|c| c.to_ascii_lowercase()).collect();

    if n_chars.len() > h_lower.len() {
        return None;
    }

    // Fast path: exact match
    if n_chars == h_lower {
        return Some(1_000 + (n_chars.len() as i32) * 10);
    }

    // Fast path: contiguous substring match (preferred over scattered subsequences)
    let needle_str: String = n_chars.iter().collect();
    let hay_str: String = h_lower.iter().collect();
    if let Some(byte_pos) = hay_str.find(&needle_str) {
        let char_pos = hay_str[..byte_pos].chars().count();
        let mut score = 600 + (n_chars.len() as i32) * 12;
        if char_pos == 0 {
            score += 220; // prefix bonus
        } else if is_boundary(&h_orig, char_pos) {
            score += 140; // word boundary bonus
        }
        // Slight preference for tighter matches
        score -= ((h_orig.len() - n_chars.len()) as i32).min(120);
        return Some(score);
    }

    // Ordered fuzzy subsequence scoring
    let mut score: i32 = 100;
    let mut ni = 0usize;
    let mut prev_match: Option<usize> = None;

    for (hi, &hc) in h_lower.iter().enumerate() {
        if hc == n_chars[ni] {
            score += 18;
            if hi == 0 {
                score += 45;
            } else if is_boundary(&h_orig, hi) {
                score += 32;
            }
            if let Some(prev) = prev_match {
                if hi == prev + 1 {
                    score += 24; // consecutive characters
                } else {
                    score -= ((hi - prev - 1) as i32 * 3).min(30);
                }
            }
            prev_match = Some(hi);
            ni += 1;
            if ni == n_chars.len() {
                score -= ((h_orig.len() - n_chars.len()) as i32).min(80);
                return Some(score.max(1));
            }
        }
    }

    None
}

fn is_boundary(chars: &[char], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = chars[idx - 1];
    let curr = chars[idx];
    matches!(
        prev,
        ' ' | '/' | '\\' | '-' | '_' | '.' | ':' | '·' | '(' | '['
    ) || (prev.is_ascii_lowercase() && curr.is_ascii_uppercase())
}

fn score_token_against_process(token: &str, proc: &ProcessInfo) -> Option<(i32, MatchField)> {
    let lower = token.to_ascii_lowercase();

    // Explicit port syntax: `:3000` or `:30`
    if let Some(port_part) = lower.strip_prefix(':') {
        if !port_part.is_empty() && port_part.chars().all(|c| c.is_ascii_digit()) {
            let mut best: Option<i32> = None;
            for b in &proc.ports {
                let p_str = b.port.to_string();
                if p_str == port_part {
                    best = Some(best.unwrap_or(0).max(2_000));
                } else if p_str.starts_with(port_part) {
                    best = Some(best.unwrap_or(0).max(1_300));
                }
            }
            return best.map(|s| (s, MatchField::Port));
        }
    }

    // Explicit PID syntax: `pid:1234`
    if let Some(pid_part) = lower.strip_prefix("pid:") {
        if !pid_part.is_empty() {
            let pid_str = proc.pid.to_string();
            if pid_str == pid_part {
                return Some((2_000, MatchField::Pid));
            }
            if pid_str.starts_with(pid_part) {
                return Some((1_200, MatchField::Pid));
            }
            return None;
        }
    }

    // Explicit WSL syntax: `wsl:` or `wsl:ubuntu`
    if let Some(distro_part) = lower.strip_prefix("wsl:") {
        return match &proc.origin {
            ProcessOrigin::Wsl(distro) => {
                if distro_part.is_empty() {
                    Some((1_000, MatchField::Origin))
                } else {
                    fuzzy_score(distro_part, distro).map(|s| (s + 400, MatchField::Origin))
                }
            }
            ProcessOrigin::Windows => None,
        };
    }

    let mut best: Option<(i32, MatchField)> = None;
    let mut consider = |score: Option<i32>, bonus: i32, field: MatchField| {
        if let Some(s) = score {
            let weighted = s + bonus;
            if best.is_none_or(|(b, _)| weighted > b) {
                best = Some((weighted, field));
            }
        }
    };

    // Numeric queries match exact/prefix ports and PIDs with top priority
    if lower.chars().all(|c| c.is_ascii_digit()) {
        for b in &proc.ports {
            let p_str = b.port.to_string();
            if p_str == lower {
                consider(Some(1_600), 250, MatchField::Port);
            } else if p_str.starts_with(&lower) {
                consider(Some(950), 150, MatchField::Port);
            }
        }
        let pid_str = proc.pid.to_string();
        if pid_str == lower {
            consider(Some(1_550), 200, MatchField::Pid);
        } else if pid_str.starts_with(&lower) {
            consider(Some(850), 100, MatchField::Pid);
        }
    }

    consider(fuzzy_score(&lower, &proc.dev.title), 180, MatchField::Title);
    consider(fuzzy_score(&lower, &proc.dev.badge), 160, MatchField::Badge);
    if let Some(proj) = &proc.dev.project_name {
        consider(fuzzy_score(&lower, proj), 150, MatchField::Project);
    }
    consider(fuzzy_score(&lower, &proc.name), 130, MatchField::Name);
    if let Some(scwd) = &proc.dev.short_cwd {
        consider(fuzzy_score(&lower, scwd), 90, MatchField::Cwd);
    }
    if let Some(cwd) = &proc.cwd {
        consider(fuzzy_score(&lower, cwd), 70, MatchField::Cwd);
    }
    if let Some(cmd) = &proc.cmdline {
        consider(fuzzy_score(&lower, cmd), 60, MatchField::Cmdline);
    }
    consider(
        fuzzy_score(&lower, proc.origin.label()),
        50,
        MatchField::Origin,
    );
    if proc.origin.is_wsl() && lower == "wsl" {
        consider(Some(900), 100, MatchField::Origin);
    }

    best
}

/// Filter and sort borrowed process references using smart system-noise hiding,
/// origin/port/category filters, and multi-token fuzzy search without cloning `ProcessInfo`.
pub fn filter_process_refs<'a>(
    processes: &[&'a ProcessInfo],
    options: &FilterOptions,
) -> Vec<FilteredProcess<'a>> {
    let tokens: Vec<&str> = options.query.split_whitespace().collect();
    let mut results = Vec::new();

    for &proc in processes {
        if !options.show_system && is_system_noise(proc) {
            continue;
        }
        if options.only_with_ports && proc.ports.is_empty() {
            continue;
        }
        match &options.origin {
            OriginFilter::All => {}
            OriginFilter::WindowsOnly if !proc.origin.is_windows() => continue,
            OriginFilter::WslOnly if !proc.origin.is_wsl() => continue,
            OriginFilter::Distro(d) if proc.origin.distro() != Some(d.as_str()) => continue,
            _ => {}
        }
        if let Some(cat) = options.category {
            if proc.dev.category != cat {
                continue;
            }
        }

        if tokens.is_empty() {
            // Default relevance score surfaces listening dev servers and active processes first.
            let mut base_score = 0i32;
            if !proc.ports.is_empty() {
                base_score += 500;
            }
            if proc.dev.is_dev_process {
                base_score += 200;
            }
            base_score += (proc.cpu_percent * 5.0) as i32;
            base_score += ((proc.memory_bytes / (64 * 1024 * 1024)) as i32).min(150);
            results.push(FilteredProcess {
                process: proc,
                score: base_score,
                matched_field: None,
            });
        } else {
            let mut total_score = 0i32;
            let mut best_field: Option<(i32, MatchField)> = None;
            let mut all_matched = true;

            for tok in &tokens {
                if let Some((s, field)) = score_token_against_process(tok, proc) {
                    total_score += s;
                    if best_field.is_none_or(|(bs, _)| s > bs) {
                        best_field = Some((s, field));
                    }
                } else {
                    all_matched = false;
                    break;
                }
            }

            if all_matched {
                results.push(FilteredProcess {
                    process: proc,
                    score: total_score,
                    matched_field: best_field.map(|(_, f)| f),
                });
            }
        }
    }

    let desc = options.sort_descending;
    results.sort_by(|a, b| {
        let ord = match options.sort_by {
            SortColumn::Relevance => a.score.cmp(&b.score),
            SortColumn::Cpu => a
                .process
                .cpu_percent
                .partial_cmp(&b.process.cpu_percent)
                .unwrap_or(Ordering::Equal),
            SortColumn::Memory => a.process.memory_bytes.cmp(&b.process.memory_bytes),
            SortColumn::Port => {
                let pa = a.process.ports.iter().map(|p| p.port).min().unwrap_or(u16::MAX);
                let pb = b.process.ports.iter().map(|p| p.port).min().unwrap_or(u16::MAX);
                // Invert so lower ports come first when descending=true or false naturally
                pb.cmp(&pa)
            }
            SortColumn::Name => b
                .process
                .display_title()
                .to_ascii_lowercase()
                .cmp(&a.process.display_title().to_ascii_lowercase()),
            SortColumn::Pid => a.process.pid.cmp(&b.process.pid),
        };
        let ordered = if desc { ord.reverse() } else { ord };
        ordered.then_with(|| a.process.pid.cmp(&b.process.pid))
    });

    results
}

/// Filter and sort processes using smart system-noise hiding, origin/port/category filters,
/// and multi-token fuzzy search.
pub fn filter_processes<'a>(
    processes: &'a [ProcessInfo],
    options: &FilterOptions,
) -> Vec<FilteredProcess<'a>> {
    let refs: Vec<&'a ProcessInfo> = processes.iter().collect();
    filter_process_refs(&refs, options)
}

/// Filter Docker/Podman containers by a fuzzy search query (matching name, image,
/// compose project/service, port numbers, runtime, or distro).
pub fn filter_containers<'a>(containers: &'a [ContainerInfo], query: &str) -> Vec<&'a ContainerInfo> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    if tokens.is_empty() {
        return containers.iter().collect();
    }

    let mut scored: Vec<(i32, &ContainerInfo)> = Vec::new();
    for c in containers {
        let mut total = 0i32;
        let mut matched_all = true;

        for tok in &tokens {
            let clean = tok.strip_prefix(':').unwrap_or(tok);
            let mut best: Option<i32> = None;
            let mut try_field = |s: Option<i32>, bonus: i32| {
                if let Some(v) = s {
                    best = Some(best.unwrap_or(i32::MIN).max(v + bonus));
                }
            };

            try_field(fuzzy_score(clean, &c.name), 150);
            try_field(fuzzy_score(clean, &c.image), 120);
            try_field(fuzzy_score(clean, &c.short_id), 80);
            try_field(fuzzy_score(clean, &c.distro), 60);
            try_field(fuzzy_score(clean, &c.runtime.to_string()), 70);
            if let Some(proj) = &c.compose_project {
                try_field(fuzzy_score(clean, proj), 110);
            }
            if let Some(svc) = &c.compose_service {
                try_field(fuzzy_score(clean, svc), 110);
            }
            for p in &c.ports {
                if let Some(hp) = p.host_port {
                    if hp.to_string().starts_with(clean) {
                        try_field(Some(1_400), 200);
                    }
                }
                if p.container_port.to_string().starts_with(clean) {
                    try_field(Some(1_100), 100);
                }
            }

            if let Some(b) = best {
                total += b;
            } else {
                matched_all = false;
                break;
            }
        }

        if matched_all {
            scored.push((total, c));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored.into_iter().map(|(_, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev_context::extract_dev_context;
    use crate::model::PortBinding;

    #[allow(clippy::too_many_arguments)]
    fn make_proc(
        pid: u32,
        origin: ProcessOrigin,
        name: &str,
        exe_path: Option<&str>,
        cmdline: Option<&str>,
        cwd: Option<&str>,
        trust: TrustStatus,
        ports: Vec<u16>,
    ) -> ProcessInfo {
        let dev = extract_dev_context(name, exe_path, cmdline, cwd);
        ProcessInfo {
            pid,
            ppid: 100,
            origin,
            name: name.into(),
            exe_path: exe_path.map(str::to_string),
            cmdline: cmdline.map(str::to_string),
            cwd: cwd.map(str::to_string),
            cpu_percent: 2.0,
            memory_bytes: 100 * 1024 * 1024,
            private_bytes: None,
            thread_count: 4,
            handle_count: None,
            session_id: Some(1),
            start_time_ticks: 1_000,
            created_at_ms: Some(1_700_000_000_000),
            user: Some("dev".into()),
            trust,
            signer: None,
            description: None,
            is_wow64: false,
            access_denied: false,
            is_system: false,
            ports: ports
                .into_iter()
                .map(|p| PortBinding::tcp("127.0.0.1", p))
                .collect(),
            dev,
        }
    }

    #[test]
    fn hides_windows_and_linux_system_noise_by_default() {
        let svchost = make_proc(
            900,
            ProcessOrigin::Windows,
            "svchost.exe",
            Some(r"C:\Windows\System32\svchost.exe"),
            Some("svchost.exe -k netsvcs"),
            None,
            TrustStatus::MicrosoftSigned,
            vec![],
        );
        let search_host = make_proc(
            901,
            ProcessOrigin::Windows,
            "SearchHost.exe",
            Some(r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS\SearchHost.exe"),
            None,
            None,
            TrustStatus::MicrosoftSigned,
            vec![],
        );
        let wow64_helper = make_proc(
            902,
            ProcessOrigin::Windows,
            "helper32.exe",
            Some(r"C:\Windows\SysWOW64\helper32.exe"),
            None,
            None,
            TrustStatus::MicrosoftSigned,
            vec![],
        );
        let vscode = make_proc(
            903,
            ProcessOrigin::Windows,
            "Code.exe",
            Some(r"C:\Users\dev\AppData\Local\Programs\Microsoft VS Code\Code.exe"),
            None,
            Some(r"C:\Users\dev\work\admin-web"),
            TrustStatus::MicrosoftSigned,
            vec![],
        );
        let nextjs = make_proc(
            904,
            ProcessOrigin::Windows,
            "node.exe",
            Some(r"C:\Program Files\nodejs\node.exe"),
            Some("node next dev -p 3000"),
            Some(r"C:\Users\dev\work\admin-web"),
            TrustStatus::VerifiedVendor,
            vec![3000],
        );
        let systemd = make_proc(
            1,
            ProcessOrigin::Wsl("Ubuntu".into()),
            "systemd",
            Some("/lib/systemd/systemd"),
            None,
            None,
            TrustStatus::Unknown,
            vec![],
        );

        assert!(is_system_noise(&svchost));
        assert!(is_system_noise(&search_host));
        assert!(is_system_noise(&wow64_helper));
        assert!(is_system_noise(&systemd));
        assert!(!is_system_noise(&vscode));
        assert!(!is_system_noise(&nextjs));

        let all = vec![svchost, search_host, wow64_helper, vscode, nextjs, systemd];
        let hidden = filter_processes(&all, &FilterOptions::default());
        assert_eq!(hidden.len(), 2);

        let shown = filter_processes(
            &all,
            &FilterOptions {
                show_system: true,
                ..Default::default()
            },
        );
        assert_eq!(shown.len(), 6);
    }

    #[test]
    fn fuzzy_search_matches_ports_pids_titles_and_cwds() {
        let nextjs = make_proc(
            4200,
            ProcessOrigin::Windows,
            "node.exe",
            Some(r"C:\Program Files\nodejs\node.exe"),
            Some("node next dev -p 3000"),
            Some(r"C:\Users\dev\work\admin-web"),
            TrustStatus::VerifiedVendor,
            vec![3000],
        );
        let uvicorn = make_proc(
            5100,
            ProcessOrigin::Windows,
            "python.exe",
            Some(r"C:\Python312\python.exe"),
            Some("python -m uvicorn billing.main:app --port 8000"),
            Some(r"C:\Users\dev\work\billing-api"),
            TrustStatus::VerifiedVendor,
            vec![8000],
        );
        let wsl_redis = make_proc(
            777,
            ProcessOrigin::Wsl("Ubuntu-24.04".into()),
            "redis-server",
            Some("/usr/bin/redis-server"),
            Some("redis-server *:6380"),
            Some("/home/dev"),
            TrustStatus::Unknown,
            vec![6380],
        );
        let list = vec![nextjs, uvicorn, wsl_redis];

        // Port lookup with `:` prefix
        let port_res = filter_processes(
            &list,
            &FilterOptions {
                query: ":3000".into(),
                ..Default::default()
            },
        );
        assert_eq!(port_res.len(), 1);
        assert_eq!(port_res[0].process.pid, 4200);
        assert_eq!(port_res[0].matched_field, Some(MatchField::Port));

        // Multi-token fuzzy search (`py bill`)
        let multi = filter_processes(
            &list,
            &FilterOptions {
                query: "py bill".into(),
                ..Default::default()
            },
        );
        assert_eq!(multi.len(), 1);
        assert_eq!(multi[0].process.pid, 5100);

        // PID lookup
        let by_pid = filter_processes(
            &list,
            &FilterOptions {
                query: "pid:777".into(),
                ..Default::default()
            },
        );
        assert_eq!(by_pid.len(), 1);
        assert_eq!(by_pid[0].process.pid, 777);

        // WSL prefix lookup
        let by_wsl = filter_processes(
            &list,
            &FilterOptions {
                query: "wsl:ubu".into(),
                ..Default::default()
            },
        );
        assert_eq!(by_wsl.len(), 1);
        assert_eq!(by_wsl[0].process.pid, 777);
    }

    #[test]
    fn fuzzy_score_ranks_prefix_above_scattered_subsequence() {
        let prefix = fuzzy_score("next", "next dev").unwrap();
        let scattered = fuzzy_score("next", "n_e_x_something_t").unwrap();
        assert!(prefix > scattered);
        assert!(fuzzy_score("zzz", "node.exe").is_none());
    }

    #[test]
    fn rejects_spoofed_and_traversal_windows_system_paths_in_noise_filter() {
        let spoof = make_proc(
            9001,
            ProcessOrigin::Windows,
            "payload.exe",
            Some(r"C:\Users\attacker\windows\system32\payload.exe"),
            None,
            None,
            TrustStatus::Unsigned,
            vec![],
        );
        assert!(!is_system_noise(&spoof));

        let traversal = make_proc(
            9002,
            ProcessOrigin::Windows,
            "evil.exe",
            Some(r"C:\Windows\System32\..\Users\evil.exe"),
            None,
            None,
            TrustStatus::Unsigned,
            vec![],
        );
        assert!(!is_system_noise(&traversal));

        let real_sys = make_proc(
            9003,
            ProcessOrigin::Windows,
            "customsvc.exe",
            Some(r"\\?\C:\Windows\System32\customsvc.exe"),
            None,
            None,
            TrustStatus::Unknown,
            vec![],
        );
        assert!(is_system_noise(&real_sys));
    }
}
