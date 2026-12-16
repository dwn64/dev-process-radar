//! Collector, WSL manager, and action executor trait contracts shared across crates.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::{HostSnapshot, ProcessIdentity, ProcessInfo, ProcessOrigin, WslHostStatus};
use crate::wsl::{ContainerActionKind, ContainerRuntime, WslDistroSnapshot};

/// Unified error type returned by collectors, WSL managers, and action executors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    AccessDenied(String),
    NotFound(String),
    PidReused {
        pid: u32,
        expected_ticks: u64,
        actual_ticks: u64,
    },
    Unsupported(String),
    WslError(String),
    ContainerError(String),
    Io(String),
    Protocol(String),
    Other(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::AccessDenied(msg) => write!(f, "access denied: {msg}"),
            CoreError::NotFound(msg) => write!(f, "not found: {msg}"),
            CoreError::PidReused {
                pid,
                expected_ticks,
                actual_ticks,
            } => write!(
                f,
                "PID {pid} was reused (expected start={expected_ticks}, actual={actual_ticks}); aborted for safety"
            ),
            CoreError::Unsupported(msg) => write!(f, "unsupported on this platform: {msg}"),
            CoreError::WslError(msg) => write!(f, "WSL error: {msg}"),
            CoreError::ContainerError(msg) => write!(f, "container error: {msg}"),
            CoreError::Io(msg) => write!(f, "I/O error: {msg}"),
            CoreError::Protocol(msg) => write!(f, "protocol error: {msg}"),
            CoreError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for CoreError {}

impl From<std::io::Error> for CoreError {
    fn from(err: std::io::Error) -> Self {
        CoreError::Io(err.to_string())
    }
}

/// Termination politeness level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillMode {
    /// Graceful close (`WM_CLOSE` on Windows / `SIGTERM` on Linux).
    Graceful,
    /// Immediate termination (`TerminateProcess` on Windows / `SIGKILL` on Linux).
    Force,
}

/// Whether to terminate only the target PID or its entire descendant process tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillScope {
    Single,
    ProcessTree,
}

/// User-initiated action emitted by `radar-ui` and executed by `radar-app`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionRequest {
    KillProcess {
        target: ProcessIdentity,
        mode: KillMode,
        scope: KillScope,
    },
    ContainerAction {
        distro: String,
        runtime: ContainerRuntime,
        container_id: String,
        action: ContainerActionKind,
    },
    OpenFolder {
        path: String,
        origin: ProcessOrigin,
    },
    CopyText {
        text: String,
    },
    RefreshNow,
}

/// Result returned to the UI after executing an [`ActionRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionOutcome {
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub affected_pids: Vec<u32>,
}

impl ActionOutcome {
    pub fn success(message: impl Into<String>, affected_pids: Vec<u32>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            affected_pids,
        }
    }

    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            affected_pids: Vec::new(),
        }
    }
}

/// Native host OS process & listening-port collector (implemented by `radar-win` and `DemoDataProvider`).
pub trait ProcessCollector: Send {
    fn collect_host(&mut self) -> Result<HostSnapshot, CoreError>;

    /// Release large reusable buffers/caches while hidden in the tray.
    ///
    /// Default is a no-op; backends repopulate cleanly on the next [`Self::collect_host`].
    fn on_park(&mut self) {}
}

/// Zero-wake WSL2 monitor & command bridge (implemented by `radar-wsl-host` and `DemoDataProvider`).
pub trait WslManager: Send {
    /// Inspect WSL status and return the latest cached distro snapshots.
    ///
    /// Receives the current host process list so implementations can check for `vmmemWSL` /
    /// `vmmem` before ever spawning `wsl.exe`.
    fn poll(&mut self, host_processes: &[ProcessInfo]) -> (WslHostStatus, Vec<WslDistroSnapshot>);

    /// Terminate a process inside a running WSL distro.
    fn kill_wsl_process(
        &mut self,
        distro: &str,
        pid: u32,
        start_time_ticks: u64,
        mode: KillMode,
        scope: KillScope,
    ) -> Result<ActionOutcome, CoreError>;

    /// Start, stop, restart, or kill a Docker/Podman container inside a WSL distro.
    fn container_action(
        &mut self,
        distro: &str,
        runtime: ContainerRuntime,
        container_id: &str,
        action: ContainerActionKind,
    ) -> Result<ActionOutcome, CoreError>;

    /// Gracefully shut down any persistent WSL agent pipes.
    fn shutdown(&mut self);

    /// Release persistent pipes/threads while hidden in the tray; re-attaches on next poll.
    fn on_park(&mut self) {}

    /// Ensure an active distro pipe is attached before executing an action while paused.
    fn ensure_distro_pipe_for_action(&mut self, _distro: &str, _host_processes: &[ProcessInfo]) {}
}

/// Host process & shell action executor (implemented by `radar-win` and `DemoDataProvider`).
pub trait ActionExecutor: Send {
    fn kill_host_process(
        &mut self,
        target: &ProcessIdentity,
        snapshot: &[ProcessInfo],
        mode: KillMode,
        scope: KillScope,
    ) -> Result<ActionOutcome, CoreError>;

    fn open_folder(&mut self, path: &str, origin: &ProcessOrigin) -> Result<ActionOutcome, CoreError>;
}
