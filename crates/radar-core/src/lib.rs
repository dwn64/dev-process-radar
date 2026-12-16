//! Core domain types, WSL JSONL protocol, filtering, developer-context extraction,
//! process tree construction, collector/action traits, and interactive demo data
//! for **Dev Process Radar**.

pub mod demo;
pub mod dev_context;
pub mod filter;
pub mod model;
pub mod traits;
pub mod tree;
pub mod wsl;

pub use demo::DemoDataProvider;
pub use dev_context::{
    extract_dev_context, infer_project_name, normalize_icon_cache_key, shorten_cwd, split_cmdline,
};
pub use filter::{
    filter_containers, filter_process_refs, filter_processes, fuzzy_score, is_system_noise,
    is_windows_system_exe_path, is_wsl_vm_process, FilterOptions, FilteredProcess, MatchField,
    OriginFilter, SortColumn,
};
pub use model::{
    DevCategory, DevContext, HostSnapshot, PortBinding, ProcessIdentity, ProcessInfo,
    ProcessOrigin, Protocol, SnapshotStats, SystemSnapshot, TrustStatus, WslHostStatus,
};
pub use traits::{
    ActionExecutor, ActionOutcome, ActionRequest, CoreError, KillMode, KillScope,
    ProcessCollector, WslManager,
};
pub use tree::{ProcessTree, TreeRow};
pub use wsl::{
    decode_jsonl, encode_jsonl, read_limited_line, AgentCommand, AgentEvent, ContainerActionKind,
    ContainerInfo, ContainerRuntime, ContainerState, LineRead, PortMapping, WslDistroSnapshot,
    WSL_PROTOCOL_VERSION,
};

/// Windows FILETIME epoch offset (1601-01-01 to 1970-01-01) in 100-nanosecond intervals.
const WINDOWS_EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;

/// Convert a Windows `FILETIME` (100ns intervals since 1601-01-01 UTC) to Unix epoch milliseconds.
pub fn filetime_to_unix_ms(filetime_100ns: u64) -> Option<u64> {
    filetime_100ns
        .checked_sub(WINDOWS_EPOCH_DIFF_100NS)
        .map(|diff| diff / 10_000)
}

/// Format a byte count into a compact human-readable string (e.g. `"142.5 MB"`, `"1.24 GB"`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Format an elapsed duration in milliseconds into a compact uptime string (e.g. `"42s"`, `"14m"`, `"3h 12m"`, `"2d 4h"`).
pub fn format_uptime_ms(elapsed_ms: u64) -> String {
    let total_secs = elapsed_ms / 1000;
    let days = total_secs / 86_400;
    let hours = (total_secs % 86_400) / 3_600;
    let mins = (total_secs % 3_600) / 60;
    let secs = total_secs % 60;

    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m {secs}s")
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_windows_filetime_to_unix_ms() {
        // 1970-01-01T00:00:00Z
        assert_eq!(filetime_to_unix_ms(WINDOWS_EPOCH_DIFF_100NS), Some(0));
        // 1970-01-01T00:00:01Z
        assert_eq!(
            filetime_to_unix_ms(WINDOWS_EPOCH_DIFF_100NS + 10_000_000),
            Some(1_000)
        );
        assert_eq!(filetime_to_unix_ms(0), None);
    }

    #[test]
    fn formats_bytes_and_uptime() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(64 * 1024), "64 KB");
        assert_eq!(format_bytes(150 * 1024 * 1024), "150.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");

        assert_eq!(format_uptime_ms(42_000), "42s");
        assert_eq!(format_uptime_ms(125_000), "2m 5s");
        assert_eq!(format_uptime_ms(3 * 3_600_000 + 12 * 60_000), "3h 12m");
        assert_eq!(format_uptime_ms(2 * 86_400_000 + 4 * 3_600_000), "2d 4h");
    }
}
