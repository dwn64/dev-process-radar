//! Native Windows process, PEB command-line/CWD, Authenticode trust, listening-port
//! collector, and safe process-tree terminator for Dev Process Radar.
//!
//! Architecture inspired by System Informer:
//! - Single-syscall `NtQuerySystemInformation(SystemProcessInformation)` with unredacted
//!   `phnt` x64 [`nt_types::PhSystemProcessInformation`] layout.
//! - Remote PEB `CommandLine` & `CurrentDirectory` inspection supporting both native 64-bit
//!   and 32-bit WoW64 targets, with graceful PPL / `ERROR_ACCESS_DENIED` degradation and
//!   RAII [`HANDLE`] management.
//! - Cached Microsoft Authenticode (`WinVerifyTrust` + `CryptQueryObject`), version-resource,
//!   and fast-path system directory trust classifier.
//! - IPv4 + IPv6 listening TCP & bound UDP port attribution via `GetExtendedTcpTable` /
//!   `GetExtendedUdpTable`.
//! - Safe PID-reuse-verified single & bottom-up process-tree termination (`WM_CLOSE` graceful +
//!   suspend-then-terminate force kill) and shell-safe Windows Explorer reveal.
//!
//! On non-Windows hosts this crate compiles cleanly with lightweight stubs returning
//! [`CoreError::Unsupported`] while exposing all pure parsing, layout, cache, and conversion
//! modules for Linux CI unit testing.

pub mod actions;
pub mod icons;
pub mod net;
pub mod nt_types;
pub mod trust;

#[cfg(windows)]
mod collector;
#[cfg(windows)]
mod handle;
#[cfg(windows)]
mod peb;

use radar_core::{
    ActionExecutor, ActionOutcome, CoreError, HostSnapshot, KillMode, KillScope, ProcessCollector,
    ProcessIdentity, ProcessInfo, ProcessOrigin,
};
use thiserror::Error;

/// Structured native Windows error diagnostics convertible into [`CoreError`].
#[derive(Debug, Error)]
pub enum WinError {
    #[error("NT status error 0x{status:08X} in {operation}")]
    NtStatus {
        operation: &'static str,
        status: u32,
    },
    #[error("Win32 error {code} in {operation}")]
    Win32 { operation: &'static str, code: u32 },
    #[error("unsupported on non-Windows host: {0}")]
    Unsupported(&'static str),
}

impl From<WinError> for CoreError {
    fn from(err: WinError) -> Self {
        match err {
            WinError::Unsupported(msg) => CoreError::Unsupported(msg.to_string()),
            other => CoreError::Io(other.to_string()),
        }
    }
}

/// Native Windows process & listening-port collector.
///
/// Implements:
/// - Fast process enumeration (`NtQuerySystemInformation(SystemProcessInformation)`).
/// - Remote PEB inspection (`CommandLine`, `CurrentDirectory`, WoW64 support, PPL/access-denied handling).
/// - Cached Authenticode / publisher inspection for Microsoft system-noise classification.
/// - IPv4 + IPv6 listening TCP/UDP port attribution (`GetExtendedTcpTable` / `GetExtendedUdpTable`).
#[derive(Debug, Default)]
pub struct WindowsCollector {
    #[cfg(windows)]
    inner: collector::NativeWindowsCollector,
    #[cfg(not(windows))]
    _private: (),
}

impl WindowsCollector {
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            Self {
                inner: collector::NativeWindowsCollector::new(),
            }
        }
        #[cfg(not(windows))]
        {
            Self { _private: () }
        }
    }
}

impl ProcessCollector for WindowsCollector {
    fn collect_host(&mut self) -> Result<HostSnapshot, CoreError> {
        #[cfg(windows)]
        {
            self.inner.collect_host()
        }
        #[cfg(not(windows))]
        {
            Err(CoreError::Unsupported(
                "WindowsCollector requires Windows; run with --demo on Linux".into(),
            ))
        }
    }

    fn on_park(&mut self) {
        #[cfg(windows)]
        {
            self.inner.on_park();
        }
    }
}

/// Native Windows process termination and shell integration executor.
///
/// Implements:
/// - PID-reuse verified single & bottom-up tree termination (`WM_CLOSE` graceful +
///   suspend-then-terminate `TerminateProcess` force).
/// - Opening process working directories / revealing executables in Windows Explorer without
///   shell injection (including `\\wsl.localhost\<distro>\...` paths).
#[derive(Debug, Default)]
pub struct WindowsActionExecutor {
    _private: (),
}

impl WindowsActionExecutor {
    pub fn new() -> Self {
        Self { _private: () }
    }

    /// Reveal a file directly in Windows Explorer using `explorer.exe /select,"<path>"`
    /// without shell interpolation.
    pub fn open_location(
        &mut self,
        path: &str,
        origin: &ProcessOrigin,
    ) -> Result<ActionOutcome, CoreError> {
        #[cfg(windows)]
        {
            actions::open_folder(path, origin, Some(true))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, origin);
            Err(CoreError::Unsupported(
                "WindowsActionExecutor requires Windows; run with --demo on Linux".into(),
            ))
        }
    }
}

impl ActionExecutor for WindowsActionExecutor {
    fn kill_host_process(
        &mut self,
        target: &ProcessIdentity,
        snapshot: &[ProcessInfo],
        mode: KillMode,
        scope: KillScope,
    ) -> Result<ActionOutcome, CoreError> {
        #[cfg(windows)]
        {
            actions::kill_host_process(target, snapshot, mode, scope)
        }
        #[cfg(not(windows))]
        {
            let _ = (target, snapshot, mode, scope);
            Err(CoreError::Unsupported(
                "WindowsActionExecutor requires Windows; run with --demo on Linux".into(),
            ))
        }
    }

    fn open_folder(
        &mut self,
        path: &str,
        origin: &ProcessOrigin,
    ) -> Result<ActionOutcome, CoreError> {
        #[cfg(windows)]
        {
            actions::open_folder(path, origin, None)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, origin);
            Err(CoreError::Unsupported(
                "WindowsActionExecutor requires Windows; run with --demo on Linux".into(),
            ))
        }
    }
}

#[cfg(all(test, not(windows)))]
mod non_windows_tests {
    use super::*;

    #[test]
    fn non_windows_stubs_return_unsupported_cleanly() {
        let mut collector = WindowsCollector::new();
        assert!(matches!(
            collector.collect_host(),
            Err(CoreError::Unsupported(_))
        ));

        let mut executor = WindowsActionExecutor::new();
        let target = ProcessIdentity::new(ProcessOrigin::Windows, 1234, 999);
        assert!(matches!(
            executor.kill_host_process(&target, &[], KillMode::Force, KillScope::Single),
            Err(CoreError::Unsupported(_))
        ));
        assert!(matches!(
            executor.open_folder(r"C:\Users\dev", &ProcessOrigin::Windows),
            Err(CoreError::Unsupported(_))
        ));
        assert!(matches!(
            executor.open_location(r"C:\Users\dev\app.exe", &ProcessOrigin::Windows),
            Err(CoreError::Unsupported(_))
        ));
    }
}
