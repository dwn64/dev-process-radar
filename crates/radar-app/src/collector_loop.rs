//! Dedicated background collector & action execution thread for **Dev Process Radar**.
//!
//! Guarantees **0% CPU polling when hidden in tray** (or paused):
//! - Shares `Arc<AtomicBool>` (`window_visible`, `paused`) and a `crossbeam_channel` command queue.
//! - While hidden (`window_visible == false`) or paused, the worker thread blocks indefinitely
//!   on `cmd_rx.recv()` with zero timers, zero OS process queries, and zero UI repaints.
//! - The instant the window becomes visible (`CollectorCommand::Wake`) or the user triggers
//!   `RefreshNow` / an action, the worker wakes immediately, executes off the UI thread, pushes
//!   a fresh `Arc<SystemSnapshot>`, and requests a UI repaint.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use radar_core::{
    is_wsl_vm_process, ActionExecutor, ActionOutcome, ActionRequest, DemoDataProvider,
    ProcessCollector, ProcessInfo, ProcessOrigin, SystemSnapshot, WslHostStatus, WslManager,
};
use radar_win::icons::{ExtractedIcon, IconExtractorCache, MAX_CACHED_KEYS};
use radar_win::{WindowsActionExecutor, WindowsCollector};
use radar_wsl_host::{AgentBinarySource, NativeWslManager, WslConfig};

/// Maximum newly seen executables extracted per collector snapshot tick.
pub const MAX_ICONS_PER_TICK: usize = 32;

/// Environment variable overriding the location of the static Linux `radar-wsl-agent` binary.
pub const ENV_WSL_AGENT_PATH: &str = "RADAR_WSL_AGENT_PATH";

/// Commands sent from the UI thread or tray/hotkey callbacks to the background collector thread.
#[derive(Debug, Clone)]
pub enum CollectorCommand {
    /// Window transitioned hidden -> visible (or live resumed); collect immediately if visible.
    Wake,
    /// A brand-new window session was created from tray; clear icon dedupe cache and refresh once.
    WakeForNewWindow,
    /// Window was hidden; immediately transition to indefinite parked `recv()` with zero timers.
    Park,
    /// Force an immediate snapshot collection (even when paused).
    RefreshNow,
    /// Execute a process, container, or shell action off the UI thread, then refresh immediately.
    ExecuteAction(ActionRequest),
    /// Adjust polling cadence while visible.
    #[allow(dead_code)]
    SetInterval(Duration),
    /// Gracefully shut down WSL pipes and terminate the background thread.
    Shutdown,
}

/// Events emitted by the background collector thread back to the UI thread.
#[derive(Debug, Clone)]
pub enum CollectorEvent {
    Snapshot(Arc<SystemSnapshot>),
    ActionResult(ActionOutcome),
    Icons(Vec<(String, Arc<ExtractedIcon>)>),
}

/// Coalesced events drained atomically on the UI thread.
#[derive(Debug, Default)]
pub struct DrainedEvents {
    pub snapshot: Option<Arc<SystemSnapshot>>,
    pub outcomes: Vec<ActionOutcome>,
    pub icons: Vec<(String, Arc<ExtractedIcon>)>,
}

/// Owned collector/WSL/action backend moved onto the background thread.
pub enum CollectorBackend {
    Demo {
        provider: DemoDataProvider,
        wsl_stopped: bool,
    },
    Native {
        collector: Box<dyn ProcessCollector>,
        wsl: Box<dyn WslManager>,
        executor: Box<dyn ActionExecutor>,
        last_host_processes: Vec<ProcessInfo>,
        icon_cache: IconExtractorCache,
    },
}

impl CollectorBackend {
    /// Create a demo backend backed by [`DemoDataProvider`].
    pub fn demo(wsl_stopped: bool) -> Self {
        Self::Demo {
            provider: DemoDataProvider::new(),
            wsl_stopped,
        }
    }

    /// Create the native Windows backend (`WindowsCollector` + `NativeWslManager` + `WindowsActionExecutor`).
    pub fn native(interval_ms: u64) -> Self {
        let agent_source = resolve_wsl_agent_source();
        let agent_binary_path = match &agent_source {
            Some(AgentBinarySource::HostPath(path)) => Some(path.clone()),
            _ => None,
        };
        let wsl_config = WslConfig {
            agent_binary_path,
            poll_interval_ms: interval_ms,
        };
        let mut wsl = NativeWslManager::new(wsl_config);
        if let Some(source) = agent_source {
            wsl = wsl.with_binary_source(source);
        }

        Self::Native {
            collector: Box::new(WindowsCollector::new()),
            wsl: Box::new(wsl),
            executor: Box::new(WindowsActionExecutor::new()),
            last_host_processes: Vec::new(),
            icon_cache: IconExtractorCache::new(),
        }
    }

    /// Construct a custom boxed backend (primarily for unit tests).
    #[cfg(test)]
    pub fn custom(
        collector: Box<dyn ProcessCollector>,
        wsl: Box<dyn WslManager>,
        executor: Box<dyn ActionExecutor>,
    ) -> Self {
        Self::Native {
            collector,
            wsl,
            executor,
            last_host_processes: Vec::new(),
            icon_cache: IconExtractorCache::new(),
        }
    }

    /// Extract newly seen local `.exe` icons for `snapshot` (no-op in demo backend).
    pub fn extract_new_icons(
        &mut self,
        snapshot: &SystemSnapshot,
        max_per_tick: usize,
    ) -> Vec<(String, Arc<ExtractedIcon>)> {
        let _ = MAX_CACHED_KEYS;
        match self {
            CollectorBackend::Demo { .. } => Vec::new(),
            CollectorBackend::Native { icon_cache, .. } => icon_cache
                .extract_new_for_snapshot(snapshot, max_per_tick)
                .into_iter()
                .map(|(k, icon)| (k, Arc::new(icon)))
                .collect(),
        }
    }

    /// Reset per-session extracted icon cache (e.g. before a new window opens from tray).
    pub fn reset_icon_cache(&mut self) {
        if let CollectorBackend::Native { icon_cache, .. } = self {
            icon_cache.clear();
        }
    }

    /// Collect a fresh unified [`SystemSnapshot`].
    pub fn collect_snapshot(&mut self) -> SystemSnapshot {
        match self {
            CollectorBackend::Demo {
                provider,
                wsl_stopped,
            } => {
                let mut host = provider
                    .collect_host()
                    .expect("demo host collection is infallible");
                if *wsl_stopped {
                    // Strip vmmem/vmmemWSL so DemoDataProvider's own zero-wake gate triggers naturally.
                    host.processes.retain(|p| !is_wsl_vm_process(p));
                    let (wsl_status, wsl_distros) = provider.poll(&host.processes);
                    debug_assert!(matches!(wsl_status, WslHostStatus::Sleeping));
                    debug_assert!(wsl_distros.is_empty());
                    SystemSnapshot::from_parts(host, WslHostStatus::Sleeping, Vec::new(), true)
                } else {
                    let (wsl_status, wsl_distros) = provider.poll(&host.processes);
                    SystemSnapshot::from_parts(host, wsl_status, wsl_distros, true)
                }
            }
            CollectorBackend::Native {
                collector,
                wsl,
                last_host_processes,
                ..
            } => match collector.collect_host() {
                Ok(host) => {
                    *last_host_processes = host.processes.clone();
                    let (wsl_status, wsl_distros) = wsl.poll(&host.processes);
                    SystemSnapshot::from_parts(host, wsl_status, wsl_distros, false)
                }
                Err(err) => SystemSnapshot {
                    warnings: vec![err.to_string()],
                    ..Default::default()
                },
            },
        }
    }

    /// Execute a single [`ActionRequest`] and return an [`ActionOutcome`].
    pub fn execute_action(&mut self, req: ActionRequest) -> ActionOutcome {
        let result = match self {
            CollectorBackend::Demo { provider, .. } => provider.execute_action(&req),
            CollectorBackend::Native {
                executor,
                wsl,
                last_host_processes,
                ..
            } => match req {
                ActionRequest::KillProcess {
                    target,
                    mode,
                    scope,
                } => match &target.origin {
                    ProcessOrigin::Windows => {
                        executor.kill_host_process(&target, last_host_processes, mode, scope)
                    }
                    ProcessOrigin::Wsl(distro) => {
                        wsl.ensure_distro_pipe_for_action(distro, last_host_processes);
                        wsl.kill_wsl_process(
                            distro,
                            target.pid,
                            target.start_time_ticks,
                            mode,
                            scope,
                        )
                    }
                },
                ActionRequest::ContainerAction {
                    distro,
                    runtime,
                    container_id,
                    action,
                } => {
                    wsl.ensure_distro_pipe_for_action(&distro, last_host_processes);
                    wsl.container_action(&distro, runtime, &container_id, action)
                }
                ActionRequest::OpenFolder { path, origin } => executor.open_folder(&path, &origin),
                ActionRequest::CopyText { text } => Ok(ActionOutcome::success(
                    format!("Copied {} chars", text.len()),
                    vec![],
                )),
                ActionRequest::RefreshNow => Ok(ActionOutcome::success("Refreshed", vec![])),
            },
        };

        match result {
            Ok(outcome) => outcome,
            Err(err) => ActionOutcome::failure(err.to_string()),
        }
    }

    /// Park only WSL pipes while UI is visible + paused (preserves `last_host_processes`
    /// so user actions on already-listed host processes remain instant).
    pub fn on_pause(&mut self) {
        match self {
            CollectorBackend::Demo { provider, .. } => {
                WslManager::on_park(provider);
            }
            CollectorBackend::Native { wsl, .. } => {
                wsl.on_park();
            }
        }
    }

    /// Release large OS/WSL buffers and pipes while hidden in the tray.
    ///
    /// Backends repopulate cleanly on the next [`Self::collect_snapshot`].
    pub fn on_park(&mut self) {
        match self {
            CollectorBackend::Demo { provider, .. } => {
                ProcessCollector::on_park(provider);
                WslManager::on_park(provider);
            }
            CollectorBackend::Native {
                collector,
                wsl,
                last_host_processes,
                icon_cache,
                ..
            } => {
                collector.on_park();
                wsl.on_park();
                last_host_processes.clear();
                last_host_processes.shrink_to_fit();
                icon_cache.clear();
            }
        }
    }

    /// Gracefully tear down any persistent WSL agent pipes.
    pub fn shutdown(&mut self) {
        match self {
            CollectorBackend::Demo { provider, .. } => provider.shutdown(),
            CollectorBackend::Native { wsl, .. } => wsl.shutdown(),
        }
    }
}

/// Handle to the background collector thread owned by the desktop application.
pub struct CollectorRuntime {
    cmd_tx: Sender<CollectorCommand>,
    event_rx: Receiver<CollectorEvent>,
    shutdown_done_rx: Receiver<()>,
    window_visible: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl CollectorRuntime {
    /// Spawn the background collector thread.
    ///
    /// If `collect_immediately` is true and `window_visible` is true, collects one snapshot
    /// immediately on startup before entering the interval loop.
    pub fn spawn(
        mut backend: CollectorBackend,
        interval: Duration,
        window_visible: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
        collect_immediately: bool,
        on_update: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<CollectorCommand>();
        let (event_tx, event_rx) = unbounded::<CollectorEvent>();
        let (shutdown_done_tx, shutdown_done_rx) = bounded::<()>(1);

        let thread_visible = Arc::clone(&window_visible);
        let thread_paused = Arc::clone(&paused);

        struct ShutdownGuard<'a> {
            backend: &'a mut CollectorBackend,
            done_tx: Sender<()>,
        }
        impl Drop for ShutdownGuard<'_> {
            fn drop(&mut self) {
                self.backend.shutdown();
                let _ = self.done_tx.try_send(());
            }
        }

        let join_handle = thread::Builder::new()
            .name("radar-collector".to_string())
            .spawn(move || {
                let guard = ShutdownGuard {
                    backend: &mut backend,
                    done_tx: shutdown_done_tx,
                };
                run_collector_loop(
                    guard.backend,
                    interval,
                    collect_immediately,
                    &thread_visible,
                    &thread_paused,
                    &cmd_rx,
                    &event_tx,
                    &on_update,
                );
            })
            .expect("failed to spawn radar-collector thread");

        Self {
            cmd_tx,
            event_rx,
            shutdown_done_rx,
            window_visible,
            paused,
            join_handle: Some(join_handle),
        }
    }

    /// Clone the command sender for tray/hotkey event handlers.
    #[allow(dead_code)]
    pub fn cmd_sender(&self) -> Sender<CollectorCommand> {
        self.cmd_tx.clone()
    }

    /// Notify the collector that a brand-new window opened from the tray and needs a fresh
    /// snapshot + icon batch even if previously paused or parked mid-burst.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn wake_for_new_window(&self) {
        self.window_visible.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(CollectorCommand::WakeForNewWindow);
    }

    /// Notify the collector that the window became visible and needs an immediate snapshot
    /// (coalesced into a single command so rapid reopen never triggers duplicate polls).
    #[allow(dead_code)]
    pub fn wake_and_refresh(&self) {
        self.window_visible.store(true, Ordering::Release);
        let cmd = if self.paused.load(Ordering::Acquire) {
            CollectorCommand::RefreshNow
        } else {
            CollectorCommand::Wake
        };
        let _ = self.cmd_tx.send(cmd);
    }

    /// Notify the collector that the window became visible and should immediately refresh.
    #[allow(dead_code)]
    pub fn wake(&self) {
        self.window_visible.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(CollectorCommand::Wake);
    }

    /// Park the collector immediately with zero timers while hidden in tray.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn park(&self) {
        self.window_visible.store(false, Ordering::Release);
        let _ = self.cmd_tx.send(CollectorCommand::Park);
    }

    /// Trigger an immediate out-of-band snapshot collection.
    pub fn refresh_now(&self) {
        let _ = self.cmd_tx.send(CollectorCommand::RefreshNow);
    }

    /// Queue an [`ActionRequest`] to execute off the UI thread.
    pub fn execute_action(&self, req: ActionRequest) {
        let _ = self.cmd_tx.send(CollectorCommand::ExecuteAction(req));
    }

    /// Synchronize the UI's pause toggle with the background polling loop.
    pub fn sync_paused(&self, is_paused: bool) {
        let was_paused = self.paused.swap(is_paused, Ordering::AcqRel);
        if was_paused && !is_paused && self.window_visible.load(Ordering::Acquire) {
            let _ = self.cmd_tx.send(CollectorCommand::Wake);
        } else if !was_paused && is_paused {
            let _ = self.cmd_tx.send(CollectorCommand::Park);
        }
    }

    /// Drain all queued collector events, returning the newest snapshot (if any), action
    /// outcomes, and any newly extracted `.exe` icons.
    pub fn drain_events(&self) -> DrainedEvents {
        let mut drained = DrainedEvents::default();

        while let Ok(event) = self.event_rx.try_recv() {
            match event {
                CollectorEvent::Snapshot(snap) => drained.snapshot = Some(snap),
                CollectorEvent::ActionResult(outcome) => drained.outcomes.push(outcome),
                CollectorEvent::Icons(batch) => drained.icons.extend(batch),
            }
        }

        drained
    }

    /// Gracefully stop the background thread and clean up WSL pipes (bounded 400ms wait).
    pub fn shutdown(&mut self) {
        self.shutdown_bounded(Duration::from_millis(400));
    }

    /// Stop the background thread, waiting at most `timeout` for it to signal completion.
    ///
    /// If the thread has not finished (e.g. a wedged WSL/OS call), the handle is detached so
    /// application exit can never hang indefinitely.
    pub fn shutdown_bounded(&mut self, timeout: Duration) {
        let _ = self.cmd_tx.send(CollectorCommand::Shutdown);
        if let Some(handle) = self.join_handle.take() {
            if self.shutdown_done_rx.recv_timeout(timeout).is_ok() {
                let _ = handle.join();
            }
            // Otherwise drop `handle`, detaching the thread cleanly.
        }
    }
}

impl Drop for CollectorRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[allow(clippy::too_many_arguments)]
fn run_collector_loop(
    backend: &mut CollectorBackend,
    mut interval: Duration,
    collect_immediately: bool,
    window_visible: &AtomicBool,
    paused: &AtomicBool,
    cmd_rx: &Receiver<CollectorCommand>,
    event_tx: &Sender<CollectorEvent>,
    on_update: &Arc<dyn Fn() + Send + Sync>,
) {
    let push_snapshot = |backend: &mut CollectorBackend| {
        let snap = Arc::new(backend.collect_snapshot());
        let _ = event_tx.send(CollectorEvent::Snapshot(Arc::clone(&snap)));
        (on_update)();
        if window_visible.load(Ordering::Acquire) {
            let icons = backend.extract_new_icons(&snap, MAX_ICONS_PER_TICK);
            if !icons.is_empty() {
                let _ = event_tx.send(CollectorEvent::Icons(icons));
                (on_update)();
            }
        }
    };

    if collect_immediately
        && window_visible.load(Ordering::Acquire)
        && !paused.load(Ordering::Acquire)
    {
        push_snapshot(backend);
    }

    loop {
        let is_active =
            window_visible.load(Ordering::Acquire) && !paused.load(Ordering::Acquire);

        let cmd = if !is_active {
            // 0% CPU when hidden in tray or paused: block cleanly until woken.
            match cmd_rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            }
        } else {
            match cmd_rx.recv_timeout(interval) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        };

        match cmd {
            None => {
                // Periodic timer tick: re-verify window is still visible & unpaused before polling OS APIs.
                if window_visible.load(Ordering::Acquire) && !paused.load(Ordering::Acquire) {
                    push_snapshot(backend);
                }
            }
            Some(first_cmd) => {
                if !handle_command(
                    first_cmd,
                    backend,
                    &mut interval,
                    window_visible,
                    paused,
                    event_tx,
                    on_update,
                    cmd_rx,
                ) {
                    break;
                }
            }
        }
    }
}

/// Process a command (plus any immediately coalesced commands). Returns `false` on shutdown.
#[allow(clippy::too_many_arguments)]
fn handle_command(
    first_cmd: CollectorCommand,
    backend: &mut CollectorBackend,
    interval: &mut Duration,
    window_visible: &AtomicBool,
    paused: &AtomicBool,
    event_tx: &Sender<CollectorEvent>,
    on_update: &Arc<dyn Fn() + Send + Sync>,
    cmd_rx: &Receiver<CollectorCommand>,
) -> bool {
    let mut pending = vec![first_cmd];
    while let Ok(next) = cmd_rx.try_recv() {
        pending.push(next);
    }

    if pending
        .iter()
        .any(|c| matches!(c, CollectorCommand::Shutdown))
    {
        return false;
    }

    let mut saw_park = false;
    let mut reset_icons = false;
    let mut need_snapshot = false;
    let mut explicit_refresh = false;

    for cmd in pending {
        match cmd {
            CollectorCommand::Shutdown => return false,
            CollectorCommand::Park => {
                saw_park = true;
                need_snapshot = false;
                explicit_refresh = false;
            }
            CollectorCommand::SetInterval(dur) => {
                *interval = dur;
            }
            CollectorCommand::Wake => {
                saw_park = false;
                if window_visible.load(Ordering::Acquire) && !paused.load(Ordering::Acquire) {
                    need_snapshot = true;
                }
            }
            CollectorCommand::WakeForNewWindow => {
                saw_park = false;
                reset_icons = true;
                if window_visible.load(Ordering::Acquire) {
                    explicit_refresh = true;
                    need_snapshot = true;
                }
            }
            CollectorCommand::RefreshNow => {
                explicit_refresh = true;
                need_snapshot = true;
            }
            CollectorCommand::ExecuteAction(req) => {
                if matches!(req, ActionRequest::RefreshNow) {
                    explicit_refresh = true;
                    need_snapshot = true;
                } else {
                    let outcome = backend.execute_action(req);
                    let _ = event_tx.send(CollectorEvent::ActionResult(outcome));
                    explicit_refresh = true;
                    need_snapshot = true;
                }
            }
        }
    }

    if reset_icons {
        backend.reset_icon_cache();
    }

    let visible_now = window_visible.load(Ordering::Acquire);
    let paused_now = paused.load(Ordering::Acquire);
    if need_snapshot && (explicit_refresh || (visible_now && !paused_now)) {
        let snap = Arc::new(backend.collect_snapshot());
        let _ = event_tx.send(CollectorEvent::Snapshot(Arc::clone(&snap)));
        (on_update)();
        if window_visible.load(Ordering::Acquire) {
            let icons = backend.extract_new_icons(&snap, MAX_ICONS_PER_TICK);
            if !icons.is_empty() {
                let _ = event_tx.send(CollectorEvent::Icons(icons));
                (on_update)();
            }
        }
    }

    if !visible_now {
        if saw_park || need_snapshot {
            // Guarantee OS buffers and WSL pipes stay released when hidden in tray.
            backend.on_park();
        }
    } else if paused_now && (saw_park || need_snapshot) {
        // Also close persistent WSL pipes when paused so WSL agent stops polling in background.
        backend.on_pause();
    }

    true
}

/// Compile-time embedded static Linux `radar-wsl-agent` binary when built with `RADAR_EMBED_WSL_AGENT`.
#[cfg(has_embedded_wsl_agent)]
const EMBEDDED_WSL_AGENT: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/embedded_wsl_agent.bin"));

/// Return the compile-time embedded static Linux `radar-wsl-agent` bytes, if present.
pub fn embedded_wsl_agent_bytes() -> Option<&'static [u8]> {
    #[cfg(has_embedded_wsl_agent)]
    {
        Some(EMBEDDED_WSL_AGENT)
    }
    #[cfg(not(has_embedded_wsl_agent))]
    {
        None
    }
}

/// Resolve the static Linux `radar-wsl-agent` binary source in priority order:
/// 1. Explicit `RADAR_WSL_AGENT_PATH` environment variable
/// 2. Sibling `radar-wsl-agent` file next to the executable
/// 3. Compile-time embedded `radar-wsl-agent` bytes (when built with `RADAR_EMBED_WSL_AGENT`)
pub fn resolve_wsl_agent_source() -> Option<AgentBinarySource> {
    let env_val = std::env::var(ENV_WSL_AGENT_PATH).ok();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    resolve_wsl_agent_source_from(
        env_val.as_deref(),
        exe_dir.as_deref(),
        embedded_wsl_agent_bytes(),
    )
}

/// Pure helper for resolving [`AgentBinarySource`] (testable without mutating process env).
pub fn resolve_wsl_agent_source_from(
    env_override: Option<&str>,
    exe_dir: Option<&Path>,
    embedded: Option<&'static [u8]>,
) -> Option<AgentBinarySource> {
    if let Some(path) = resolve_wsl_agent_path_from(env_override, exe_dir) {
        return Some(AgentBinarySource::HostPath(path));
    }
    embedded
        .filter(|bytes| !bytes.is_empty())
        .map(AgentBinarySource::EmbeddedBytes)
}

/// Pure helper for locating `radar-wsl-agent` (testable without mutating process env).
pub fn resolve_wsl_agent_path_from(
    env_override: Option<&str>,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }

    let dir = exe_dir?;
    let candidates = [
        "radar-wsl-agent",
        "radar-wsl-agent-linux-x86_64",
        "radar-wsl-agent-x86_64-unknown-linux-musl",
        "assets/radar-wsl-agent",
    ];
    for rel in candidates {
        let candidate = dir.join(rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::{
        ContainerActionKind, ContainerRuntime, CoreError, HostSnapshot, KillMode, KillScope,
        ProcessIdentity, WslDistroSnapshot,
    };
    use std::sync::atomic::AtomicUsize;

    struct CountingCollector {
        polls: Arc<AtomicUsize>,
    }

    impl ProcessCollector for CountingCollector {
        fn collect_host(&mut self) -> Result<HostSnapshot, CoreError> {
            self.polls.fetch_add(1, Ordering::SeqCst);
            Ok(HostSnapshot::default())
        }
    }

    struct CountingWsl {
        shutdown_called: Arc<AtomicBool>,
    }

    impl WslManager for CountingWsl {
        fn poll(
            &mut self,
            _host_processes: &[ProcessInfo],
        ) -> (WslHostStatus, Vec<WslDistroSnapshot>) {
            (WslHostStatus::Sleeping, Vec::new())
        }

        fn kill_wsl_process(
            &mut self,
            _distro: &str,
            _pid: u32,
            _start_time_ticks: u64,
            _mode: KillMode,
            _scope: KillScope,
        ) -> Result<ActionOutcome, CoreError> {
            Ok(ActionOutcome::success("ok", vec![]))
        }

        fn container_action(
            &mut self,
            _distro: &str,
            _runtime: ContainerRuntime,
            _container_id: &str,
            _action: ContainerActionKind,
        ) -> Result<ActionOutcome, CoreError> {
            Ok(ActionOutcome::success("ok", vec![]))
        }

        fn shutdown(&mut self) {
            self.shutdown_called.store(true, Ordering::SeqCst);
        }
    }

    struct DummyExecutor;
    impl ActionExecutor for DummyExecutor {
        fn kill_host_process(
            &mut self,
            _target: &ProcessIdentity,
            _snapshot: &[ProcessInfo],
            _mode: KillMode,
            _scope: KillScope,
        ) -> Result<ActionOutcome, CoreError> {
            Ok(ActionOutcome::success("killed", vec![]))
        }

        fn open_folder(
            &mut self,
            _path: &str,
            _origin: &ProcessOrigin,
        ) -> Result<ActionOutcome, CoreError> {
            Ok(ActionOutcome::success("opened", vec![]))
        }
    }

    #[test]
    fn hidden_collector_parks_with_zero_polls_and_wakes_immediately() {
        let polls = Arc::new(AtomicUsize::new(0));
        let repaints = Arc::new(AtomicUsize::new(0));
        let shutdown_called = Arc::new(AtomicBool::new(false));
        let visible = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));

        let backend = CollectorBackend::custom(
            Box::new(CountingCollector {
                polls: Arc::clone(&polls),
            }),
            Box::new(CountingWsl {
                shutdown_called: Arc::clone(&shutdown_called),
            }),
            Box::new(DummyExecutor),
        );

        let repaints_cb = Arc::clone(&repaints);
        let mut runtime = CollectorRuntime::spawn(
            backend,
            Duration::from_millis(25),
            Arc::clone(&visible),
            Arc::clone(&paused),
            true,
            Arc::new(move || {
                repaints_cb.fetch_add(1, Ordering::SeqCst);
            }),
        );

        // Stay hidden for > 4x polling interval: zero OS polls, zero repaints!
        thread::sleep(Duration::from_millis(120));
        assert_eq!(polls.load(Ordering::SeqCst), 0);
        assert_eq!(repaints.load(Ordering::SeqCst), 0);

        // Wake when shown -> immediate snapshot + repaint.
        runtime.wake();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while polls.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(polls.load(Ordering::SeqCst) >= 1);
        assert!(repaints.load(Ordering::SeqCst) >= 1);
        let events = runtime.drain_events();
        assert!(events.snapshot.is_some());

        // Hide again -> parks and stops polling.
        runtime.park();
        thread::sleep(Duration::from_millis(40));
        let count_after_park = polls.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(120));
        assert_eq!(polls.load(Ordering::SeqCst), count_after_park);

        runtime.shutdown();
        assert!(shutdown_called.load(Ordering::SeqCst));
    }

    #[test]
    fn demo_wsl_stopped_mode_triggers_zero_wake_sleeping_state() {
        let mut active = CollectorBackend::demo(false);
        let active_snap = active.collect_snapshot();
        assert!(matches!(
            active_snap.wsl_status,
            WslHostStatus::Active { .. }
        ));
        assert!(!active_snap.wsl_distros.is_empty());

        let mut stopped = CollectorBackend::demo(true);
        let stopped_snap = stopped.collect_snapshot();
        assert_eq!(stopped_snap.wsl_status, WslHostStatus::Sleeping);
        assert!(stopped_snap.wsl_distros.is_empty());
        assert!(!stopped_snap.host_processes.iter().any(is_wsl_vm_process));
    }

    #[test]
    fn demo_action_executes_off_thread_and_refreshes_snapshot() {
        let visible = Arc::new(AtomicBool::new(true));
        let paused = Arc::new(AtomicBool::new(true)); // Paused so only explicit actions trigger snapshots.
        let mut backend = CollectorBackend::demo(false);
        let initial = backend.collect_snapshot();
        let target = initial
            .host_processes
            .iter()
            .find(|p| p.pid == 17400) // redis-server.exe in DemoDataProvider
            .expect("demo redis process")
            .identity();

        let mut runtime = CollectorRuntime::spawn(
            backend,
            Duration::from_secs(5),
            visible,
            paused,
            false,
            Arc::new(|| {}),
        );

        runtime.execute_action(ActionRequest::KillProcess {
            target: target.clone(),
            mode: KillMode::Force,
            scope: KillScope::Single,
        });

        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let mut got_outcome = None;
        let mut got_snap = None;
        while (got_outcome.is_none() || got_snap.is_none())
            && std::time::Instant::now() < deadline
        {
            let drained = runtime.drain_events();
            if drained.snapshot.is_some() {
                got_snap = drained.snapshot;
            }
            if let Some(o) = drained.outcomes.into_iter().next() {
                got_outcome = Some(o);
            }
            thread::sleep(Duration::from_millis(10));
        }

        let outcome = got_outcome.expect("expected action outcome");
        assert!(outcome.ok, "expected kill to succeed: {}", outcome.message);
        let snap = got_snap.expect("expected post-action snapshot");
        assert!(
            snap.find_process(&ProcessOrigin::Windows, target.pid)
                .is_none(),
            "terminated PID should disappear from refreshed snapshot"
        );
        runtime.shutdown();
    }

    #[test]
    fn resolves_wsl_agent_path_from_env_or_sibling() {
        assert_eq!(
            resolve_wsl_agent_path_from(Some("C:\\tools\\radar-wsl-agent"), None),
            Some(PathBuf::from("C:\\tools\\radar-wsl-agent"))
        );
        assert_eq!(resolve_wsl_agent_path_from(Some("   "), None), None);

        let tmp = std::env::temp_dir().join(format!("radar-agent-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let sibling = tmp.join("radar-wsl-agent");
        std::fs::write(&sibling, b"stub").expect("write temp stub");

        let resolved = resolve_wsl_agent_path_from(None, Some(&tmp));
        assert_eq!(resolved, Some(sibling.clone()));

        let _ = std::fs::remove_file(&sibling);
        let _ = std::fs::remove_dir(&tmp);
    }

    #[test]
    fn resolves_wsl_agent_source_with_env_sibling_and_embedded_priority() {
        const FAKE_ELF: &[u8] = b"\x7fELFstub-embedded-agent";

        let tmp =
            std::env::temp_dir().join(format!("radar-agent-src-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let sibling = tmp.join("radar-wsl-agent");
        std::fs::write(&sibling, b"stub").expect("write temp sibling");

        // 1. Explicit RADAR_WSL_AGENT_PATH wins over sibling and embedded.
        assert_eq!(
            resolve_wsl_agent_source_from(
                Some("C:\\override\\radar-wsl-agent"),
                Some(&tmp),
                Some(FAKE_ELF),
            ),
            Some(AgentBinarySource::HostPath(PathBuf::from(
                "C:\\override\\radar-wsl-agent"
            )))
        );

        // 2. Sibling file wins over embedded when env var is unset or blank.
        assert_eq!(
            resolve_wsl_agent_source_from(Some("   "), Some(&tmp), Some(FAKE_ELF)),
            Some(AgentBinarySource::HostPath(sibling.clone()))
        );

        let _ = std::fs::remove_file(&sibling);

        // 3. Falls back to compile-time embedded bytes when no env var or sibling exists.
        assert_eq!(
            resolve_wsl_agent_source_from(None, Some(&tmp), Some(FAKE_ELF)),
            Some(AgentBinarySource::EmbeddedBytes(FAKE_ELF))
        );

        // 4. Empty embedded bytes or None yields None.
        assert_eq!(
            resolve_wsl_agent_source_from(None, Some(&tmp), Some(b"")),
            None
        );
        assert_eq!(resolve_wsl_agent_source_from(None, Some(&tmp), None), None);

        let _ = std::fs::remove_dir(&tmp);
    }

    #[test]
    fn sync_paused_stops_periodic_polling_and_resumes_immediately() {
        let polls = Arc::new(AtomicUsize::new(0));
        let visible = Arc::new(AtomicBool::new(true));
        let paused = Arc::new(AtomicBool::new(true));

        let backend = CollectorBackend::custom(
            Box::new(CountingCollector {
                polls: Arc::clone(&polls),
            }),
            Box::new(CountingWsl {
                shutdown_called: Arc::new(AtomicBool::new(false)),
            }),
            Box::new(DummyExecutor),
        );

        let mut runtime = CollectorRuntime::spawn(
            backend,
            Duration::from_millis(25),
            visible,
            paused,
            true,
            Arc::new(|| {}),
        );

        // Started paused -> zero polls.
        thread::sleep(Duration::from_millis(100));
        assert_eq!(polls.load(Ordering::SeqCst), 0);

        // Unpause -> wakes immediately and collects.
        runtime.sync_paused(false);
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while polls.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(polls.load(Ordering::SeqCst) >= 1);

        // Pause again -> stops polling.
        runtime.sync_paused(true);
        thread::sleep(Duration::from_millis(40));
        let count_when_paused = polls.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(polls.load(Ordering::SeqCst), count_when_paused);

        runtime.shutdown();
    }

    #[test]
    fn rapid_park_wake_cycles_recover_and_stop_cleanly() {
        let polls = Arc::new(AtomicUsize::new(0));
        let repaints = Arc::new(AtomicUsize::new(0));
        let shutdown_called = Arc::new(AtomicBool::new(false));
        let visible = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));

        let backend = CollectorBackend::custom(
            Box::new(CountingCollector {
                polls: Arc::clone(&polls),
            }),
            Box::new(CountingWsl {
                shutdown_called: Arc::clone(&shutdown_called),
            }),
            Box::new(DummyExecutor),
        );

        let repaints_cb = Arc::clone(&repaints);
        let mut runtime = CollectorRuntime::spawn(
            backend,
            Duration::from_millis(30),
            Arc::clone(&visible),
            Arc::clone(&paused),
            false,
            Arc::new(move || {
                repaints_cb.fetch_add(1, Ordering::SeqCst);
            }),
        );

        // Rapid close -> reopen -> close and reopen bursts.
        for _ in 0..20 {
            runtime.park();
            runtime.wake();
            runtime.refresh_now();
            runtime.wake();
            runtime.refresh_now();
            runtime.park();
        }
        // End hidden: allow queue to settle and verify zero background polling while parked.
        thread::sleep(Duration::from_millis(60));
        let parked_polls = polls.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(120));
        assert_eq!(
            polls.load(Ordering::SeqCst),
            parked_polls,
            "collector must stay parked with zero polls after rapid close/reopen bursts"
        );
        let _ = runtime.drain_events();

        // Final rapid wake -> must deliver a fresh snapshot cleanly even after Park+WakeForNewWindow.
        let before = polls.load(Ordering::SeqCst);
        runtime.park();
        runtime.wake_for_new_window();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while polls.load(Ordering::SeqCst) == before && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(polls.load(Ordering::SeqCst) > before);
        let drained = runtime.drain_events();
        assert!(drained.snapshot.is_some());

        runtime.shutdown();
        assert!(shutdown_called.load(Ordering::SeqCst));
    }

    struct PausableWsl {
        shutdown_called: Arc<AtomicBool>,
        park_calls: Arc<AtomicUsize>,
    }

    impl WslManager for PausableWsl {
        fn poll(
            &mut self,
            _host_processes: &[ProcessInfo],
        ) -> (WslHostStatus, Vec<WslDistroSnapshot>) {
            (WslHostStatus::Sleeping, Vec::new())
        }

        fn kill_wsl_process(
            &mut self,
            _distro: &str,
            _pid: u32,
            _start_time_ticks: u64,
            _mode: KillMode,
            _scope: KillScope,
        ) -> Result<ActionOutcome, CoreError> {
            Ok(ActionOutcome::success("ok", vec![]))
        }

        fn container_action(
            &mut self,
            _distro: &str,
            _runtime: ContainerRuntime,
            _container_id: &str,
            _action: ContainerActionKind,
        ) -> Result<ActionOutcome, CoreError> {
            Ok(ActionOutcome::success("ok", vec![]))
        }

        fn on_park(&mut self) {
            self.park_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn shutdown(&mut self) {
            self.shutdown_called.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn sync_paused_parks_wsl_pipes_even_while_window_is_visible() {
        let polls = Arc::new(AtomicUsize::new(0));
        let park_calls = Arc::new(AtomicUsize::new(0));
        let shutdown_called = Arc::new(AtomicBool::new(false));
        let visible = Arc::new(AtomicBool::new(true));
        let paused = Arc::new(AtomicBool::new(false));

        let backend = CollectorBackend::custom(
            Box::new(CountingCollector {
                polls: Arc::clone(&polls),
            }),
            Box::new(PausableWsl {
                shutdown_called: Arc::clone(&shutdown_called),
                park_calls: Arc::clone(&park_calls),
            }),
            Box::new(DummyExecutor),
        );

        let mut runtime = CollectorRuntime::spawn(
            backend,
            Duration::from_secs(5),
            visible,
            paused,
            true,
            Arc::new(|| {}),
        );

        runtime.sync_paused(true);
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while park_calls.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            park_calls.load(Ordering::SeqCst) >= 1,
            "pausing while window is visible must park WSL pipes"
        );
        runtime.shutdown();
        assert!(shutdown_called.load(Ordering::SeqCst));
    }
}
