//! Windows zero-wake WSL2 detector and persistent single-pipe JSONL runner.
//!
//! Guarantees that stopped WSL distributions are NEVER woken up:
//! `NativeWslManager::poll` inspects the host process list for `vmmemWSL` / `vmmem` first and
//! immediately returns [`WslHostStatus::Sleeping`] when the WSL2 VM is not running.

use std::path::PathBuf;

use radar_core::{
    is_wsl_vm_process, ActionOutcome, ContainerActionKind, ContainerRuntime, CoreError, KillMode,
    KillScope, ProcessInfo, WslDistroSnapshot, WslHostStatus, WslManager,
};

/// Configuration for [`NativeWslManager`].
#[derive(Debug, Clone)]
pub struct WslConfig {
    /// Optional path to the prebuilt static `radar-wsl-agent` Linux binary.
    pub agent_binary_path: Option<PathBuf>,
    /// Periodic push interval requested from attached agents (ms).
    pub poll_interval_ms: u64,
}

impl Default for WslConfig {
    fn default() -> Self {
        Self {
            agent_binary_path: None,
            poll_interval_ms: 2_000,
        }
    }
}

/// Zero-wake WSL2 host manager.
///
/// Phase 2 (`radar-wsl-host`) will implement:
/// - Running distro discovery (`wsl.exe --list --running --quiet` with `CREATE_NO_WINDOW`) ONLY when `vmmemWSL`/`vmmem` is active.
/// - Persistent single-pipe `wsl.exe -d <distro> --exec <agent>` spawning and automatic cleanup when a distro stops.
/// - Background stdout JSONL reader thread + synchronized `ActionRequest` dispatch.
#[derive(Debug, Default)]
pub struct NativeWslManager {
    config: WslConfig,
}

impl NativeWslManager {
    pub fn new(config: WslConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &WslConfig {
        &self.config
    }
}

impl WslManager for NativeWslManager {
    fn poll(&mut self, host_processes: &[ProcessInfo]) -> (WslHostStatus, Vec<WslDistroSnapshot>) {
        // Zero-wake gate: never invoke `wsl.exe` unless `vmmemWSL` / `vmmem` is already running.
        let vm_active = host_processes.iter().any(is_wsl_vm_process);
        if !vm_active {
            return (WslHostStatus::Sleeping, Vec::new());
        }

        // TODO(phase2-wsl-host): Query running distros and return cached snapshots from persistent pipes.
        (
            WslHostStatus::Active {
                running_distros: Vec::new(),
            },
            Vec::new(),
        )
    }

    fn kill_wsl_process(
        &mut self,
        distro: &str,
        _pid: u32,
        _start_time_ticks: u64,
        _mode: KillMode,
        _scope: KillScope,
    ) -> Result<ActionOutcome, CoreError> {
        // TODO(phase2-wsl-host): Forward AgentCommand::KillProcess over persistent pipe.
        Err(CoreError::WslError(format!(
            "WSL pipe for '{distro}' pending Phase 2 implementation"
        )))
    }

    fn container_action(
        &mut self,
        distro: &str,
        _runtime: ContainerRuntime,
        _container_id: &str,
        _action: ContainerActionKind,
    ) -> Result<ActionOutcome, CoreError> {
        // TODO(phase2-wsl-host): Forward AgentCommand::ContainerAction over persistent pipe.
        Err(CoreError::WslError(format!(
            "WSL container action for '{distro}' pending Phase 2 implementation"
        )))
    }

    fn shutdown(&mut self) {
        // TODO(phase2-wsl-host): Send AgentCommand::Shutdown to all attached distro pipes.
    }
}
