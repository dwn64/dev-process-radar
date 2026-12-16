//! Native Windows process, PEB command-line/CWD, Authenticode trust, listening-port
//! collector, and safe process-tree terminator for Dev Process Radar.
//!
//! On non-Windows hosts this crate compiles as a lightweight stub returning
//! [`CoreError::Unsupported`] so the workspace builds cleanly on Linux for preview & CI.

use radar_core::{
    ActionExecutor, ActionOutcome, CoreError, HostSnapshot, KillMode, KillScope, ProcessCollector,
    ProcessIdentity, ProcessInfo, ProcessOrigin,
};

/// Native Windows process & listening-port collector.
///
/// Phase 2 (`radar-win`) will implement:
/// - Fast process enumeration (`NtQuerySystemInformation(SystemProcessInformation)`).
/// - Remote PEB inspection (`CommandLine`, `CurrentDirectory`, WoW64 support, PPL/access-denied handling).
/// - Cached Authenticode / publisher inspection for Microsoft system-noise classification.
/// - IPv4 + IPv6 listening TCP/UDP port attribution (`GetExtendedTcpTable` / `GetExtendedUdpTable`).
#[derive(Debug, Default)]
pub struct WindowsCollector {
    _private: (),
}

impl WindowsCollector {
    pub fn new() -> Self {
        Self { _private: () }
    }
}

impl ProcessCollector for WindowsCollector {
    fn collect_host(&mut self) -> Result<HostSnapshot, CoreError> {
        #[cfg(windows)]
        {
            // TODO(phase2-win): Replace with NtQuerySystemInformation + PEB + IP Helper collector.
            Err(CoreError::Unsupported(
                "WindowsCollector native implementation pending Phase 2".into(),
            ))
        }
        #[cfg(not(windows))]
        {
            Err(CoreError::Unsupported(
                "WindowsCollector requires Windows; run with --demo on Linux".into(),
            ))
        }
    }
}

/// Native Windows process termination and shell integration executor.
///
/// Phase 2 (`radar-win`) will implement:
/// - PID-reuse verified single & bottom-up tree termination (`WM_CLOSE` graceful + `TerminateProcess` force).
/// - Opening process working directories / revealing executables in Windows Explorer.
#[derive(Debug, Default)]
pub struct WindowsActionExecutor {
    _private: (),
}

impl WindowsActionExecutor {
    pub fn new() -> Self {
        Self { _private: () }
    }
}

impl ActionExecutor for WindowsActionExecutor {
    fn kill_host_process(
        &mut self,
        _target: &ProcessIdentity,
        _snapshot: &[ProcessInfo],
        _mode: KillMode,
        _scope: KillScope,
    ) -> Result<ActionOutcome, CoreError> {
        #[cfg(windows)]
        {
            // TODO(phase2-win): Implement PID-reuse guarded WM_CLOSE / TerminateProcess tree kill.
            Err(CoreError::Unsupported(
                "WindowsActionExecutor kill pending Phase 2".into(),
            ))
        }
        #[cfg(not(windows))]
        {
            Err(CoreError::Unsupported(
                "WindowsActionExecutor requires Windows; run with --demo on Linux".into(),
            ))
        }
    }

    fn open_folder(
        &mut self,
        _path: &str,
        _origin: &ProcessOrigin,
    ) -> Result<ActionOutcome, CoreError> {
        #[cfg(windows)]
        {
            // TODO(phase2-win): Implement explorer.exe / ShellExecuteW folder reveal (including \\wsl$).
            Err(CoreError::Unsupported(
                "WindowsActionExecutor open_folder pending Phase 2".into(),
            ))
        }
        #[cfg(not(windows))]
        {
            Err(CoreError::Unsupported(
                "WindowsActionExecutor requires Windows; run with --demo on Linux".into(),
            ))
        }
    }
}
