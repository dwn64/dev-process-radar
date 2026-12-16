//! Zero-wake Windows WSL2 detector and persistent single-pipe JSONL host manager.
//!
//! ## Zero-Wake Guarantee
//! [`NativeWslManager::poll`] inspects the Windows host process list using
//! [`radar_core::is_wsl_vm_process`] (`vmmemWSL` / `vmmem` / `wslhost`) **before** ever invoking
//! `wsl.exe`. When the WSL2 VM is not running, all active pipes are immediately closed and
//! [`WslHostStatus::Sleeping`] is returned with zero `wsl.exe` spawns.
//!
//! When the WSL2 VM IS active:
//! - Active distributions are refreshed at a throttled cadence (default 6s) via
//!   `wsl.exe --list --running --quiet` (`CREATE_NO_WINDOW`) with safe UTF-16LE/UTF-8 decoding.
//! - At most **one** persistent `wsl.exe -d <distro> --exec <agent>` pipe is kept open per
//!   running distribution.
//! - Process kills and Docker/Podman container actions are sent directly over that existing
//!   stdin pipe without spawning additional `wsl.exe` processes.

pub mod pipe;
pub mod utf16;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver, TryRecvError};
use radar_core::{
    is_wsl_vm_process, ActionOutcome, AgentCommand, ContainerActionKind, ContainerRuntime,
    CoreError, KillMode, KillScope, ProcessInfo, WslDistroSnapshot, WslHostStatus, WslManager,
};

pub use crate::pipe::{
    apply_no_window, run_command_with_timeout, stage_agent_binary, system_wsl_exe_path,
    AgentBinarySource, DistroPipe, CREATE_NO_WINDOW_FLAG, DEFAULT_REMOTE_AGENT_PATH,
};
pub use crate::utf16::{decode_wsl_output, parse_running_distros, windows_path_to_wsl_path};

const DEFAULT_DISTRO_REFRESH_INTERVAL: Duration = Duration::from_secs(6);
const PIPE_RESPAWN_BACKOFF: Duration = Duration::from_secs(10);
const KILL_ACTION_TIMEOUT: Duration = Duration::from_secs(10);
const CONTAINER_ACTION_TIMEOUT: Duration = Duration::from_secs(15);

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
            poll_interval_ms: 1_500,
        }
    }
}

#[derive(Debug)]
enum BackendDiscoveryError {
    Unavailable,
    Other(String),
}

trait DistroChannel: Send + fmt::Debug {
    fn poll_alive(&mut self) -> bool;
    fn latest_snapshot(&self) -> Option<WslDistroSnapshot>;
    fn last_error(&self) -> Option<String>;
    fn send_command(&mut self, cmd: &AgentCommand) -> Result<(), CoreError>;
    fn execute_action(
        &mut self,
        request_id: u64,
        cmd: &AgentCommand,
        timeout: Duration,
    ) -> Result<ActionOutcome, CoreError>;
    fn lookup_container_socket(&self, container_id: &str) -> Option<String>;
    fn shutdown(&mut self);
}

impl DistroChannel for DistroPipe {
    fn poll_alive(&mut self) -> bool {
        DistroPipe::poll_alive(self)
    }

    fn latest_snapshot(&self) -> Option<WslDistroSnapshot> {
        DistroPipe::latest_snapshot(self)
    }

    fn last_error(&self) -> Option<String> {
        DistroPipe::last_error(self)
    }

    fn send_command(&mut self, cmd: &AgentCommand) -> Result<(), CoreError> {
        DistroPipe::send_command(self, cmd)
    }

    fn execute_action(
        &mut self,
        request_id: u64,
        cmd: &AgentCommand,
        timeout: Duration,
    ) -> Result<ActionOutcome, CoreError> {
        DistroPipe::execute_action(self, request_id, cmd, timeout)
    }

    fn lookup_container_socket(&self, container_id: &str) -> Option<String> {
        DistroPipe::lookup_container_socket(self, container_id)
    }

    fn shutdown(&mut self) {
        DistroPipe::shutdown(self);
    }
}

trait WslHostBackend: Send + Sync + fmt::Debug {
    fn list_running_distros(&self) -> Result<Vec<String>, BackendDiscoveryError>;
    fn open_pipe(
        &self,
        distro: &str,
        binary_source: Option<&AgentBinarySource>,
        remote_agent_path: &str,
        poll_interval_ms: u64,
    ) -> Result<Box<dyn DistroChannel>, CoreError>;
}

#[derive(Debug, Default)]
struct SystemWslBackend;

impl WslHostBackend for SystemWslBackend {
    fn list_running_distros(&self) -> Result<Vec<String>, BackendDiscoveryError> {
        let mut cmd = Command::new(system_wsl_exe_path());
        apply_no_window(&mut cmd);
        cmd.args(["--list", "--running", "--quiet"])
            .env("WSL_UTF8", "1");

        let output =
            match run_command_with_timeout(cmd, None, Duration::from_secs(5)) {
                Ok(out) => out,
                Err(CoreError::NotFound(_)) => {
                    return Err(BackendDiscoveryError::Unavailable);
                }
                Err(err) => {
                    return Err(BackendDiscoveryError::Other(format!(
                        "failed to invoke wsl.exe: {err}"
                    )));
                }
            };

        if !output.status.success() {
            let stdout_text = decode_wsl_output(&output.stdout);
            let stderr_text = decode_wsl_output(&output.stderr);
            let combined = format!("{stdout_text} {stderr_text}").to_ascii_lowercase();
            // `wsl.exe --list --running` returns non-zero when zero distros are currently running.
            if combined.contains("no running distributions")
                || combined.contains("has no installed distributions")
                || combined.contains("there are no running distributions")
            {
                return Ok(Vec::new());
            }
            let detail = stderr_text.trim();
            return Err(BackendDiscoveryError::Other(format!(
                "wsl.exe --list --running failed ({}): {}",
                output.status,
                if detail.is_empty() {
                    stdout_text.trim()
                } else {
                    detail
                }
            )));
        }

        Ok(parse_running_distros(&output.stdout))
    }

    fn open_pipe(
        &self,
        distro: &str,
        binary_source: Option<&AgentBinarySource>,
        remote_agent_path: &str,
        poll_interval_ms: u64,
    ) -> Result<Box<dyn DistroChannel>, CoreError> {
        let guest_exec_path = match binary_source {
            Some(source) => stage_agent_binary(distro, source, remote_agent_path)?,
            None => {
                if remote_agent_path.is_empty() {
                    return Err(CoreError::WslError(
                        "no WSL agent binary source or explicit guest path configured".into(),
                    ));
                }
                remote_agent_path.to_string()
            }
        };
        let pipe = DistroPipe::spawn_wsl(distro, &guest_exec_path, poll_interval_ms)?;
        Ok(Box::new(pipe))
    }
}

type DiscoveryResult = Result<Vec<String>, BackendDiscoveryError>;

struct InFlightOpen {
    epoch: u64,
    rx: Receiver<Result<Box<dyn DistroChannel>, CoreError>>,
}

/// Zero-wake WSL2 host manager maintaining at most one persistent JSONL pipe per running distro.
pub struct NativeWslManager {
    config: WslConfig,
    binary_source: Option<AgentBinarySource>,
    remote_agent_path: String,
    distro_refresh_interval: Duration,
    backend: Arc<dyn WslHostBackend>,
    pipes: HashMap<String, Box<dyn DistroChannel>>,
    running_distros: Vec<String>,
    last_distro_refresh: Option<Instant>,
    spawn_backoff: HashMap<String, Instant>,
    next_request_id: u64,
    last_error: Option<String>,
    wsl_unavailable: bool,
    async_io: bool,
    epoch: Arc<AtomicU64>,
    in_flight_discovery: Option<(u64, Receiver<DiscoveryResult>)>,
    in_flight_opens: HashMap<String, InFlightOpen>,
}

impl fmt::Debug for NativeWslManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeWslManager")
            .field("config", &self.config)
            .field("remote_agent_path", &self.remote_agent_path)
            .field("running_distros", &self.running_distros)
            .field("active_pipes", &self.pipes.len())
            .field("wsl_unavailable", &self.wsl_unavailable)
            .finish()
    }
}

impl Default for NativeWslManager {
    fn default() -> Self {
        Self::new(WslConfig::default())
    }
}

impl NativeWslManager {
    pub fn new(config: WslConfig) -> Self {
        let binary_source = AgentBinarySource::resolve_default(config.agent_binary_path.as_deref());
        let mut mgr =
            Self::with_backend(config, binary_source, Box::new(SystemWslBackend));
        mgr.async_io = true;
        mgr
    }

    fn with_backend(
        config: WslConfig,
        binary_source: Option<AgentBinarySource>,
        backend: Box<dyn WslHostBackend>,
    ) -> Self {
        Self {
            config,
            binary_source,
            remote_agent_path: DEFAULT_REMOTE_AGENT_PATH.to_string(),
            distro_refresh_interval: DEFAULT_DISTRO_REFRESH_INTERVAL,
            backend: Arc::from(backend),
            pipes: HashMap::new(),
            running_distros: Vec::new(),
            last_distro_refresh: None,
            spawn_backoff: HashMap::new(),
            next_request_id: 1,
            last_error: None,
            wsl_unavailable: false,
            async_io: false,
            epoch: Arc::new(AtomicU64::new(0)),
            in_flight_discovery: None,
            in_flight_opens: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_async_io(mut self, enabled: bool) -> Self {
        self.async_io = enabled;
        self
    }

    /// Override the agent binary source (e.g. embedded static musl bytes or explicit host/guest path).
    pub fn with_binary_source(mut self, source: AgentBinarySource) -> Self {
        self.binary_source = Some(source);
        self
    }

    /// Override the staging path inside the Linux distro (defaults to `/tmp/dev-process-radar-agent-v1`).
    pub fn with_remote_agent_path(mut self, path: impl Into<String>) -> Self {
        self.remote_agent_path = path.into();
        self
    }

    /// Override how often `wsl.exe --list --running --quiet` is refreshed while WSL2 is awake.
    pub fn with_distro_refresh_interval(mut self, interval: Duration) -> Self {
        self.distro_refresh_interval = interval;
        self
    }

    pub fn config(&self) -> &WslConfig {
        &self.config
    }

    /// Number of currently open persistent distro agent pipes.
    pub fn active_pipe_count(&self) -> usize {
        self.pipes.len()
    }

    /// Trigger an immediate snapshot refresh across all open persistent distro pipes
    /// without spawning any new `wsl.exe` processes.
    pub fn request_immediate_refresh(&mut self) {
        for pipe in self.pipes.values_mut() {
            let _ = pipe.send_command(&AgentCommand::Snapshot);
        }
    }

    fn alloc_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        id
    }

    fn close_all_pipes(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.in_flight_discovery = None;
        self.in_flight_opens.clear();
        let mut drained = std::mem::take(&mut self.pipes);
        for (_, mut pipe) in drained.drain() {
            pipe.shutdown();
        }
        self.running_distros.clear();
        self.last_distro_refresh = None;
        self.spawn_backoff.clear();
        self.last_error = None;
    }

    fn drain_in_flight_workers(&mut self) -> Option<WslHostStatus> {
        let current_epoch = self.epoch.load(Ordering::Acquire);

        if let Some((task_epoch, rx)) = self.in_flight_discovery.take() {
            match rx.try_recv() {
                Ok(result) => {
                    if task_epoch == current_epoch {
                        match result {
                            Ok(distros) => {
                                self.wsl_unavailable = false;
                                self.reconcile_distros(distros);
                            }
                            Err(BackendDiscoveryError::Unavailable) => {
                                self.close_all_pipes();
                                self.last_distro_refresh = Some(Instant::now());
                                self.wsl_unavailable = true;
                                return Some(WslHostStatus::Unavailable);
                            }
                            Err(BackendDiscoveryError::Other(message)) => {
                                self.last_error = Some(message.clone());
                                if self.running_distros.is_empty() {
                                    return Some(WslHostStatus::Error { message });
                                }
                            }
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.in_flight_discovery = Some((task_epoch, rx));
                }
                Err(TryRecvError::Disconnected) => {}
            }
        }

        let keys: Vec<String> = self.in_flight_opens.keys().cloned().collect();
        let now = Instant::now();
        for distro in keys {
            let Some(inflight) = self.in_flight_opens.remove(&distro) else {
                continue;
            };
            match inflight.rx.try_recv() {
                Ok(result) => {
                    let still_active = inflight.epoch == self.epoch.load(Ordering::Acquire)
                        && self.running_distros.iter().any(|d| d == &distro);
                    match result {
                        Ok(pipe) if still_active => {
                            self.pipes.insert(distro.clone(), pipe);
                            self.spawn_backoff.remove(&distro);
                            if self
                                .running_distros
                                .iter()
                                .all(|d| self.pipes.contains_key(d))
                            {
                                self.last_error = None;
                            }
                        }
                        Ok(mut pipe) => {
                            pipe.shutdown();
                        }
                        Err(err) if still_active => {
                            self.last_error = Some(err.to_string());
                            self.spawn_backoff
                                .insert(distro, now + PIPE_RESPAWN_BACKOFF);
                        }
                        Err(_) => {}
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.in_flight_opens.insert(distro, inflight);
                }
                Err(TryRecvError::Disconnected) => {}
            }
        }

        None
    }

    fn reap_dead_pipes(&mut self) {
        let now = Instant::now();
        let mut dead = Vec::new();
        for (distro, pipe) in self.pipes.iter_mut() {
            if !pipe.poll_alive() {
                dead.push(distro.clone());
            }
        }
        for distro in dead {
            if let Some(mut pipe) = self.pipes.remove(&distro) {
                pipe.shutdown();
                if let Some(err) = pipe.last_error() {
                    self.last_error = Some(format!("{distro}: {err}"));
                }
            }
            self.spawn_backoff
                .insert(distro, now + PIPE_RESPAWN_BACKOFF);
        }
    }

    fn reconcile_distros(&mut self, discovered: Vec<String>) {
        let active_set: HashSet<&str> = discovered.iter().map(String::as_str).collect();

        // Shut down pipes for distros that have stopped.
        let stale: Vec<String> = self
            .pipes
            .keys()
            .filter(|d| !active_set.contains(d.as_str()))
            .cloned()
            .collect();
        for distro in stale {
            if let Some(mut pipe) = self.pipes.remove(&distro) {
                pipe.shutdown();
            }
        }

        // Clear respawn backoff and pending async opens for any distro that stopped.
        self.spawn_backoff
            .retain(|d, _| active_set.contains(d.as_str()));
        self.in_flight_opens
            .retain(|d, _| active_set.contains(d.as_str()));

        let now = Instant::now();
        let mut last_err: Option<String> = None;

        for distro in &discovered {
            if self.pipes.contains_key(distro) || self.in_flight_opens.contains_key(distro) {
                continue;
            }
            if let Some(&retry_at) = self.spawn_backoff.get(distro) {
                if now < retry_at {
                    continue;
                }
            }

            if self.async_io {
                let (tx, rx) = bounded(1);
                let backend = Arc::clone(&self.backend);
                let distro_name = distro.clone();
                let binary_source = self.binary_source.clone();
                let remote_agent_path = self.remote_agent_path.clone();
                let interval_ms = self.config.poll_interval_ms;
                let epoch_ref = Arc::clone(&self.epoch);
                let task_epoch = self.epoch.load(Ordering::Acquire);

                if thread::Builder::new()
                    .name(format!("wsl-stage-{distro_name}"))
                    .spawn(move || {
                        let res = backend.open_pipe(
                            &distro_name,
                            binary_source.as_ref(),
                            &remote_agent_path,
                            interval_ms,
                        );
                        if epoch_ref.load(Ordering::Acquire) != task_epoch {
                            if let Ok(mut pipe) = res {
                                pipe.shutdown();
                            }
                            return;
                        }
                        if let Err(crossbeam_channel::SendError(Ok(mut pipe))) = tx.send(res) {
                            pipe.shutdown();
                        }
                    })
                    .is_ok()
                {
                    self.in_flight_opens.insert(
                        distro.clone(),
                        InFlightOpen {
                            epoch: task_epoch,
                            rx,
                        },
                    );
                }
            } else {
                match self.backend.open_pipe(
                    distro,
                    self.binary_source.as_ref(),
                    &self.remote_agent_path,
                    self.config.poll_interval_ms,
                ) {
                    Ok(pipe) => {
                        self.pipes.insert(distro.clone(), pipe);
                        self.spawn_backoff.remove(distro);
                    }
                    Err(err) => {
                        last_err = Some(err.to_string());
                        self.spawn_backoff
                            .insert(distro.clone(), now + PIPE_RESPAWN_BACKOFF);
                    }
                }
            }
        }

        self.running_distros = discovered;
        if let Some(err) = last_err {
            self.last_error = Some(err);
        } else if self
            .running_distros
            .iter()
            .all(|d| self.pipes.contains_key(d))
        {
            self.last_error = None;
        }
    }

    fn collect_cached_snapshots(&self) -> Vec<WslDistroSnapshot> {
        let mut snapshots = Vec::with_capacity(self.running_distros.len());
        for distro in &self.running_distros {
            if let Some(pipe) = self.pipes.get(distro) {
                if let Some(snap) = pipe.latest_snapshot() {
                    snapshots.push(snap);
                }
            }
        }
        snapshots
    }
}

impl Drop for NativeWslManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl WslManager for NativeWslManager {
    fn poll(&mut self, host_processes: &[ProcessInfo]) -> (WslHostStatus, Vec<WslDistroSnapshot>) {
        // Strict zero-wake gate: NEVER invoke `wsl.exe` unless `vmmemWSL` / `vmmem` / `wslhost` is live.
        let has_wsl_vm = host_processes.iter().any(is_wsl_vm_process);
        if !has_wsl_vm {
            if !self.pipes.is_empty()
                || !self.running_distros.is_empty()
                || self.last_distro_refresh.is_some()
            {
                self.close_all_pipes();
            }
            self.wsl_unavailable = false;
            return (WslHostStatus::Sleeping, Vec::new());
        }

        self.reap_dead_pipes();

        if let Some(early_status) = self.drain_in_flight_workers() {
            let snapshots = self.collect_cached_snapshots();
            return (early_status, snapshots);
        }

        let now = Instant::now();
        let should_refresh = self
            .last_distro_refresh
            .is_none_or(|t| now.duration_since(t) >= self.distro_refresh_interval);

        if should_refresh {
            if self.async_io {
                if self.in_flight_discovery.is_none() {
                    self.last_distro_refresh = Some(now);
                    let (tx, rx) = bounded(1);
                    let backend = Arc::clone(&self.backend);
                    let task_epoch = self.epoch.load(Ordering::Acquire);
                    if thread::Builder::new()
                        .name("wsl-distro-discovery".to_string())
                        .spawn(move || {
                            let res = backend.list_running_distros();
                            let _ = tx.send(res);
                        })
                        .is_ok()
                    {
                        self.in_flight_discovery = Some((task_epoch, rx));
                    }
                }
            } else {
                self.last_distro_refresh = Some(now);
                match self.backend.list_running_distros() {
                    Ok(distros) => {
                        self.wsl_unavailable = false;
                        self.reconcile_distros(distros);
                    }
                    Err(BackendDiscoveryError::Unavailable) => {
                        self.close_all_pipes();
                        // Preserve refresh timestamp so missing `wsl.exe` stays throttled to
                        // `distro_refresh_interval` instead of retrying on every poll tick.
                        self.last_distro_refresh = Some(now);
                        self.wsl_unavailable = true;
                        return (WslHostStatus::Unavailable, Vec::new());
                    }
                    Err(BackendDiscoveryError::Other(message)) => {
                        self.last_error = Some(message.clone());
                        let snapshots = self.collect_cached_snapshots();
                        if self.running_distros.is_empty() {
                            return (WslHostStatus::Error { message }, snapshots);
                        }
                    }
                }
            }
        }

        if self.wsl_unavailable {
            return (WslHostStatus::Unavailable, Vec::new());
        }

        let snapshots = self.collect_cached_snapshots();
        if let Some(message) = &self.last_error {
            if self.pipes.is_empty()
                && !self.running_distros.is_empty()
                && self.in_flight_opens.is_empty()
            {
                return (
                    WslHostStatus::Error {
                        message: message.clone(),
                    },
                    snapshots,
                );
            }
        }

        (
            WslHostStatus::Active {
                running_distros: self.running_distros.clone(),
            },
            snapshots,
        )
    }

    fn kill_wsl_process(
        &mut self,
        distro: &str,
        pid: u32,
        start_time_ticks: u64,
        mode: KillMode,
        scope: KillScope,
    ) -> Result<ActionOutcome, CoreError> {
        let request_id = self.alloc_request_id();
        let Some(pipe) = self.pipes.get_mut(distro) else {
            return Err(CoreError::WslError(format!(
                "no active WSL agent pipe for distro '{distro}'"
            )));
        };

        let cmd = AgentCommand::KillProcess {
            request_id,
            pid,
            start_time_ticks,
            force: matches!(mode, KillMode::Force),
            tree: matches!(scope, KillScope::ProcessTree),
        };
        pipe.execute_action(request_id, &cmd, KILL_ACTION_TIMEOUT)
    }

    fn container_action(
        &mut self,
        distro: &str,
        runtime: ContainerRuntime,
        container_id: &str,
        action: ContainerActionKind,
    ) -> Result<ActionOutcome, CoreError> {
        let request_id = self.alloc_request_id();
        let Some(pipe) = self.pipes.get_mut(distro) else {
            return Err(CoreError::WslError(format!(
                "no active WSL agent pipe for distro '{distro}'"
            )));
        };

        let socket_path = pipe.lookup_container_socket(container_id);
        let cmd = AgentCommand::ContainerAction {
            request_id,
            runtime,
            container_id: container_id.to_string(),
            action,
            socket_path,
        };
        pipe.execute_action(request_id, &cmd, CONTAINER_ACTION_TIMEOUT)
    }

    fn shutdown(&mut self) {
        self.close_all_pipes();
    }

    fn on_park(&mut self) {
        // Release every persistent `wsl.exe` pipe/thread while hidden in the tray; the next poll
        // re-discovers running distros and re-attaches seamlessly.
        self.close_all_pipes();
    }

    fn ensure_distro_pipe_for_action(&mut self, distro: &str, host_processes: &[ProcessInfo]) {
        if self.pipes.contains_key(distro) || !host_processes.iter().any(is_wsl_vm_process) {
            return;
        }
        if let Some(inflight) = self.in_flight_opens.remove(distro) {
            if let Ok(Ok(pipe)) = inflight.rx.recv_timeout(Duration::from_secs(3)) {
                self.pipes.insert(distro.to_string(), pipe);
                return;
            }
        }
        if let Ok(pipe) = self.backend.open_pipe(
            distro,
            self.binary_source.as_ref(),
            &self.remote_agent_path,
            self.config.poll_interval_ms,
        ) {
            self.pipes.insert(distro.to_string(), pipe);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use radar_core::{DevContext, ProcessOrigin, TrustStatus};

    fn make_host_proc(name: &str) -> ProcessInfo {
        ProcessInfo {
            pid: 100,
            ppid: 4,
            origin: ProcessOrigin::Windows,
            name: name.to_string(),
            exe_path: None,
            cmdline: None,
            cwd: None,
            cpu_percent: 0.0,
            memory_bytes: 1024 * 1024,
            private_bytes: None,
            thread_count: 1,
            handle_count: None,
            session_id: Some(1),
            start_time_ticks: 10,
            created_at_ms: Some(1_700_000_000_000),
            user: None,
            trust: TrustStatus::Unknown,
            signer: None,
            description: None,
            is_wow64: false,
            access_denied: false,
            is_system: false,
            ports: Vec::new(),
            dev: DevContext::default(),
        }
    }

    #[derive(Debug)]
    struct MockPipe {
        distro: String,
        alive: Arc<AtomicBool>,
        shutdown_count: Arc<AtomicUsize>,
        sent_commands: Arc<Mutex<Vec<AgentCommand>>>,
        snapshot: Option<WslDistroSnapshot>,
        last_err: Option<String>,
    }

    impl DistroChannel for MockPipe {
        fn poll_alive(&mut self) -> bool {
            self.alive.load(Ordering::Acquire)
        }

        fn latest_snapshot(&self) -> Option<WslDistroSnapshot> {
            self.snapshot.clone()
        }

        fn last_error(&self) -> Option<String> {
            self.last_err.clone()
        }

        fn send_command(&mut self, cmd: &AgentCommand) -> Result<(), CoreError> {
            self.sent_commands.lock().unwrap().push(cmd.clone());
            Ok(())
        }

        fn execute_action(
            &mut self,
            _request_id: u64,
            cmd: &AgentCommand,
            _timeout: Duration,
        ) -> Result<ActionOutcome, CoreError> {
            self.sent_commands.lock().unwrap().push(cmd.clone());
            Ok(ActionOutcome::success(
                format!("executed in {}", self.distro),
                vec![4242],
            ))
        }

        fn lookup_container_socket(&self, _container_id: &str) -> Option<String> {
            Some("/var/run/docker.sock".into())
        }

        fn shutdown(&mut self) {
            self.alive.store(false, Ordering::Release);
            self.shutdown_count.fetch_add(1, Ordering::SeqCst);
        }
    }

    type CommandLogMap = Arc<Mutex<HashMap<String, Arc<Mutex<Vec<AgentCommand>>>>>>;

    #[derive(Debug)]
    struct MockBackend {
        distros_to_return: Arc<Mutex<Result<Vec<String>, &'static str>>>,
        list_calls: Arc<AtomicUsize>,
        open_calls: Arc<AtomicUsize>,
        shutdown_calls: Arc<AtomicUsize>,
        commands_by_distro: CommandLogMap,
        pipe_alive_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
        delay: Duration,
    }

    impl MockBackend {
        fn new(initial_distros: Vec<&str>) -> Self {
            Self {
                distros_to_return: Arc::new(Mutex::new(Ok(initial_distros
                    .into_iter()
                    .map(String::from)
                    .collect()))),
                list_calls: Arc::new(AtomicUsize::new(0)),
                open_calls: Arc::new(AtomicUsize::new(0)),
                shutdown_calls: Arc::new(AtomicUsize::new(0)),
                commands_by_distro: Arc::new(Mutex::new(HashMap::new())),
                pipe_alive_flags: Arc::new(Mutex::new(HashMap::new())),
                delay: Duration::ZERO,
            }
        }

        fn with_delay(mut self, delay: Duration) -> Self {
            self.delay = delay;
            self
        }
    }

    impl WslHostBackend for MockBackend {
        fn list_running_distros(&self) -> Result<Vec<String>, BackendDiscoveryError> {
            if !self.delay.is_zero() {
                thread::sleep(self.delay);
            }
            self.list_calls.fetch_add(1, Ordering::SeqCst);
            let guard = self.distros_to_return.lock().unwrap();
            match &*guard {
                Ok(v) => Ok(v.clone()),
                Err("unavailable") => Err(BackendDiscoveryError::Unavailable),
                Err(msg) => Err(BackendDiscoveryError::Other((*msg).to_string())),
            }
        }

        fn open_pipe(
            &self,
            distro: &str,
            _binary_source: Option<&AgentBinarySource>,
            _remote_agent_path: &str,
            _poll_interval_ms: u64,
        ) -> Result<Box<dyn DistroChannel>, CoreError> {
            if !self.delay.is_zero() {
                thread::sleep(self.delay);
            }
            self.open_calls.fetch_add(1, Ordering::SeqCst);
            let alive = Arc::new(AtomicBool::new(true));
            let cmds = Arc::new(Mutex::new(Vec::new()));
            self.pipe_alive_flags
                .lock()
                .unwrap()
                .insert(distro.to_string(), Arc::clone(&alive));
            self.commands_by_distro
                .lock()
                .unwrap()
                .insert(distro.to_string(), Arc::clone(&cmds));

            Ok(Box::new(MockPipe {
                distro: distro.to_string(),
                alive,
                shutdown_count: Arc::clone(&self.shutdown_calls),
                sent_commands: cmds,
                snapshot: Some(WslDistroSnapshot {
                    distro: distro.to_string(),
                    collected_at_ms: 1_700_000_001_000,
                    docker_available: true,
                    ..Default::default()
                }),
                last_err: Some("exec /tmp/dev-process-radar-agent-v1: not found".into()),
            }))
        }
    }

    #[test]
    fn strict_zero_wake_never_invokes_wsl_when_vm_absent_and_cleans_up_on_sleep() {
        let backend = MockBackend::new(vec!["Ubuntu-24.04"]);
        let list_calls = Arc::clone(&backend.list_calls);
        let open_calls = Arc::clone(&backend.open_calls);
        let shutdown_calls = Arc::clone(&backend.shutdown_calls);
        let cmds_map = Arc::clone(&backend.commands_by_distro);
        let distros_ctrl = Arc::clone(&backend.distros_to_return);

        let mut mgr = NativeWslManager::with_backend(
            WslConfig::default(),
            Some(AgentBinarySource::GuestPath(
                DEFAULT_REMOTE_AGENT_PATH.into(),
            )),
            Box::new(backend),
        )
        .with_distro_refresh_interval(Duration::from_secs(60));

        // 1. No vmmemWSL in host process list -> Sleeping, ZERO wsl.exe calls!
        let no_vm = vec![make_host_proc("Code.exe"), make_host_proc("node.exe")];
        for _ in 0..5 {
            let (status, snaps) = mgr.poll(&no_vm);
            assert_eq!(status, WslHostStatus::Sleeping);
            assert!(snaps.is_empty());
        }
        assert_eq!(list_calls.load(Ordering::SeqCst), 0);
        assert_eq!(open_calls.load(Ordering::SeqCst), 0);

        // 2. vmmemWSL appears -> discovers distros once, opens ONE persistent pipe.
        let with_vm = vec![make_host_proc("Code.exe"), make_host_proc("vmmemWSL")];
        let (status, snaps) = mgr.poll(&with_vm);
        assert_eq!(
            status,
            WslHostStatus::Active {
                running_distros: vec!["Ubuntu-24.04".into()]
            }
        );
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].distro, "Ubuntu-24.04");
        assert_eq!(mgr.active_pipe_count(), 1);
        assert_eq!(list_calls.load(Ordering::SeqCst), 1);
        assert_eq!(open_calls.load(Ordering::SeqCst), 1);

        // 3. Subsequent polls within refresh interval do NOT re-run wsl --list or respawn pipes.
        let (status2, snaps2) = mgr.poll(&with_vm);
        assert!(matches!(status2, WslHostStatus::Active { .. }));
        assert_eq!(snaps2.len(), 1);
        assert_eq!(list_calls.load(Ordering::SeqCst), 1);
        assert_eq!(open_calls.load(Ordering::SeqCst), 1);

        // 4. Process kill and container action reuse the existing open pipe (0 extra spawns).
        let kill_res = mgr
            .kill_wsl_process(
                "Ubuntu-24.04",
                4242,
                99_001,
                KillMode::Force,
                KillScope::ProcessTree,
            )
            .expect("kill over persistent pipe");
        assert!(kill_res.ok);

        let ctr_res = mgr
            .container_action(
                "Ubuntu-24.04",
                ContainerRuntime::Docker,
                "abcdef123456",
                ContainerActionKind::Stop,
            )
            .expect("container action over persistent pipe");
        assert!(ctr_res.ok);
        assert_eq!(open_calls.load(Ordering::SeqCst), 1);

        let sent = cmds_map.lock().unwrap()["Ubuntu-24.04"]
            .lock()
            .unwrap()
            .clone();
        assert_eq!(sent.len(), 2);
        assert!(matches!(
            sent[0],
            AgentCommand::KillProcess {
                pid: 4242,
                force: true,
                tree: true,
                ..
            }
        ));
        assert!(matches!(
            sent[1],
            AgentCommand::ContainerAction {
                action: ContainerActionKind::Stop,
                ..
            }
        ));

        // 5. vmmemWSL stops -> immediately shuts down active pipe and returns Sleeping (no wsl.exe call!).
        let (status3, snaps3) = mgr.poll(&no_vm);
        assert_eq!(status3, WslHostStatus::Sleeping);
        assert!(snaps3.is_empty());
        assert_eq!(mgr.active_pipe_count(), 0);
        assert_eq!(shutdown_calls.load(Ordering::SeqCst), 1);
        assert_eq!(list_calls.load(Ordering::SeqCst), 1);

        // 6. Distro stops while VM stays alive -> refreshes and closes stopped distro's pipe.
        mgr = mgr.with_distro_refresh_interval(Duration::from_millis(0));
        let _ = mgr.poll(&with_vm);
        assert_eq!(mgr.active_pipe_count(), 1);
        *distros_ctrl.lock().unwrap() = Ok(Vec::new());
        let (status4, snaps4) = mgr.poll(&with_vm);
        assert_eq!(
            status4,
            WslHostStatus::Active {
                running_distros: Vec::new()
            }
        );
        assert!(snaps4.is_empty());
        assert_eq!(mgr.active_pipe_count(), 0);
        assert_eq!(shutdown_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn cleans_up_when_pipe_dies_unexpectedly_and_throttles_unavailable_wsl() {
        let backend = MockBackend::new(vec!["Debian"]);
        let list_calls = Arc::clone(&backend.list_calls);
        let alive_map = Arc::clone(&backend.pipe_alive_flags);
        let distros_ctrl = Arc::clone(&backend.distros_to_return);

        let mut mgr = NativeWslManager::with_backend(
            WslConfig::default(),
            None,
            Box::new(backend),
        )
        .with_distro_refresh_interval(Duration::from_secs(60));

        let with_vm = vec![make_host_proc("vmmem")];
        let _ = mgr.poll(&with_vm);
        assert_eq!(mgr.active_pipe_count(), 1);

        // Simulate unexpected pipe crash -> next poll reaps dead pipe and surfaces its last_error!
        alive_map.lock().unwrap()["Debian"].store(false, Ordering::Release);
        let (dead_status, _) = mgr.poll(&with_vm);
        assert_eq!(mgr.active_pipe_count(), 0);
        match dead_status {
            WslHostStatus::Error { message } => {
                assert!(
                    message.contains("Debian") && message.contains("not found"),
                    "expected surfaced pipe error, got: {message}"
                );
            }
            other => panic!("expected Error surfacing dead pipe stderr, got {other:?}"),
        }

        // Simulate missing wsl.exe -> returns Unavailable and throttles retries!
        mgr = mgr.with_distro_refresh_interval(Duration::from_millis(0));
        *distros_ctrl.lock().unwrap() = Err("unavailable");
        let (status, snaps) = mgr.poll(&with_vm);
        assert_eq!(status, WslHostStatus::Unavailable);
        assert!(snaps.is_empty());

        // Subsequent polls within the refresh interval MUST NOT re-invoke wsl.exe!
        let calls_after_unavailable = list_calls.load(Ordering::SeqCst);
        mgr = mgr.with_distro_refresh_interval(Duration::from_secs(60));
        for _ in 0..5 {
            let (st, s) = mgr.poll(&with_vm);
            assert_eq!(st, WslHostStatus::Unavailable);
            assert!(s.is_empty());
        }
        assert_eq!(
            list_calls.load(Ordering::SeqCst),
            calls_after_unavailable,
            "Unavailable state must respect distro_refresh_interval throttling"
        );
    }

    #[test]
    fn reap_dead_pipe_error_survives_same_tick_reconcile_distros() {
        let backend = MockBackend::new(vec!["Debian"]);
        let alive_map = Arc::clone(&backend.pipe_alive_flags);

        let mut mgr = NativeWslManager::with_backend(WslConfig::default(), None, Box::new(backend))
            .with_distro_refresh_interval(Duration::ZERO);
        let with_vm = vec![make_host_proc("vmmemWSL")];

        let _ = mgr.poll(&with_vm);
        assert_eq!(mgr.active_pipe_count(), 1);

        alive_map.lock().unwrap()["Debian"].store(false, Ordering::Release);
        let (status, _) = mgr.poll(&with_vm);
        match status {
            WslHostStatus::Error { message } => {
                assert!(
                    message.contains("Debian") && message.contains("not found"),
                    "same-tick reconcile_distros must preserve dead-pipe error, got: {message}"
                );
            }
            other => panic!("expected Error status when pipe died on refresh tick, got {other:?}"),
        }
    }

    #[test]
    fn async_io_poll_never_blocks_and_on_park_cleans_up_late_pipes() {
        let backend = MockBackend::new(vec!["Ubuntu-24.04"]).with_delay(Duration::from_millis(120));
        let shutdown_calls = Arc::clone(&backend.shutdown_calls);

        let mut mgr = NativeWslManager::with_backend(WslConfig::default(), None, Box::new(backend))
            .with_distro_refresh_interval(Duration::from_secs(60))
            .with_async_io(true);
        let with_vm = vec![make_host_proc("vmmemWSL")];

        let start = Instant::now();
        let (st1, _) = mgr.poll(&with_vm);
        assert!(
            start.elapsed() < Duration::from_millis(60),
            "async poll must return immediately instead of waiting on 120ms backend calls"
        );
        assert!(matches!(st1, WslHostStatus::Active { .. }));

        // Wait for async discovery to complete -> poll kicks off async open_pipe (also non-blocking).
        thread::sleep(Duration::from_millis(150));
        let start_open = Instant::now();
        let _ = mgr.poll(&with_vm);
        assert!(start_open.elapsed() < Duration::from_millis(60));

        // Park while open_pipe is still running: late pipe must be shut down instead of leaking.
        mgr.on_park();
        thread::sleep(Duration::from_millis(160));
        let _ = mgr.poll(&[make_host_proc("Code.exe")]);
        assert_eq!(mgr.active_pipe_count(), 0);
        assert_eq!(shutdown_calls.load(Ordering::SeqCst), 1);
    }
}
