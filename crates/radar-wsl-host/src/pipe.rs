//! Persistent single-pipe JSONL runner and Linux agent staging helper for running WSL2 distros.

use std::collections::HashMap;
use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Sender};
use radar_core::{
    decode_jsonl, encode_jsonl, ActionOutcome, AgentCommand, AgentEvent, CoreError,
    WslDistroSnapshot,
};

/// Default location where the static Linux `radar-wsl-agent` binary is staged inside a running distro.
pub const DEFAULT_REMOTE_AGENT_PATH: &str = "/tmp/dev-process-radar-agent-v1";

/// Win32 `CREATE_NO_WINDOW` process creation flag (`0x0800_0000`) preventing console window flashes.
pub const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;

/// Source of the Linux `radar-wsl-agent` binary to stage and execute inside running WSL2 distros.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentBinarySource {
    /// Local host filesystem path to the prebuilt static `x86_64-unknown-linux-musl` binary.
    HostPath(PathBuf),
    /// Static embedded ELF binary bytes (e.g. via `include_bytes!`).
    EmbeddedBytes(&'static [u8]),
    /// Owned ELF binary bytes.
    Bytes(Vec<u8>),
    /// Pre-installed Linux path already present inside the WSL distro.
    GuestPath(String),
}

impl AgentBinarySource {
    /// Resolve a default agent binary source from an explicit path, `RADAR_WSL_AGENT_PATH`,
    /// or a sibling `radar-wsl-agent` file next to the current executable.
    pub fn resolve_default(explicit_path: Option<&Path>) -> Option<Self> {
        if let Some(p) = explicit_path {
            return Some(AgentBinarySource::HostPath(p.to_path_buf()));
        }

        if let Ok(env_path) = std::env::var("RADAR_WSL_AGENT_PATH") {
            let trimmed = env_path.trim();
            if !trimmed.is_empty() {
                return Some(AgentBinarySource::HostPath(PathBuf::from(trimmed)));
            }
        }

        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let sibling = dir.join("radar-wsl-agent");
                if sibling.is_file() {
                    return Some(AgentBinarySource::HostPath(sibling));
                }
            }
        }

        None
    }
}

/// Apply Win32 `CREATE_NO_WINDOW` (`0x0800_0000`) on Windows so spawning `wsl.exe` never flashes a console.
pub fn apply_no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Stage the static Linux agent binary into a **currently running** WSL distro at `remote_agent_path`
/// (only if missing or byte-size mismatched), `chmod 0755`, and return the guest executable path.
///
/// Callers MUST only invoke this after verifying that `vmmemWSL` is active and `distro` is already
/// reported by `wsl.exe --list --running --quiet` (zero-wake guarantee).
pub fn stage_agent_binary(
    distro: &str,
    source: &AgentBinarySource,
    remote_agent_path: &str,
) -> Result<String, CoreError> {
    match source {
        AgentBinarySource::GuestPath(path) => Ok(path.clone()),
        AgentBinarySource::EmbeddedBytes(bytes) => {
            stage_bytes_into_distro(distro, bytes, remote_agent_path)
        }
        AgentBinarySource::Bytes(bytes) => {
            stage_bytes_into_distro(distro, bytes, remote_agent_path)
        }
        AgentBinarySource::HostPath(host_path) => {
            let bytes = std::fs::read(host_path).map_err(|e| {
                CoreError::WslError(format!(
                    "failed to read WSL agent binary '{}': {e}",
                    host_path.display()
                ))
            })?;
            stage_bytes_into_distro(distro, &bytes, remote_agent_path)
        }
    }
}

fn stage_bytes_into_distro(
    distro: &str,
    bytes: &[u8],
    remote_agent_path: &str,
) -> Result<String, CoreError> {
    if bytes.is_empty() {
        return Err(CoreError::WslError(
            "WSL agent binary source is empty".into(),
        ));
    }
    if !remote_agent_path.starts_with('/') {
        return Err(CoreError::WslError(format!(
            "remote agent path must be absolute, got '{remote_agent_path}'"
        )));
    }

    let expected_len = bytes.len().to_string();

    // Fast path: skip staging if executable already exists with identical byte length.
    let mut check = Command::new("wsl.exe");
    apply_no_window(&mut check);
    check
        .args([
            "-d",
            distro,
            "--exec",
            "/bin/sh",
            "-c",
            r#"test -x "$1" && [ "$(wc -c < "$1" 2>/dev/null | tr -d ' ')" = "$2" ]"#,
            "_",
            remote_agent_path,
            &expected_len,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if let Ok(status) = check.status() {
        if status.success() {
            return Ok(remote_agent_path.to_string());
        }
    }

    // Atomic copy + chmod 0755 + rename inside running distro via stdin (avoids ETXTBSY & shell quoting bugs).
    let mut stage = Command::new("wsl.exe");
    apply_no_window(&mut stage);
    stage
        .args([
            "-d",
            distro,
            "--exec",
            "/bin/sh",
            "-c",
            r#"tmp="$1.$$"; cat > "$tmp" && chmod 0755 "$tmp" && mv -f "$tmp" "$1""#,
            "_",
            remote_agent_path,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = stage.spawn().map_err(|e| {
        CoreError::WslError(format!(
            "failed to spawn wsl.exe to stage agent into '{distro}': {e}"
        ))
    })?;

    if let Some(mut stdin) = child.stdin.take() {
        let write_res = stdin.write_all(bytes).and_then(|()| stdin.flush());
        drop(stdin);
        if let Err(e) = write_res {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CoreError::WslError(format!(
                "failed streaming agent binary into '{distro}': {e}"
            )));
        }
    }

    let output = child.wait_with_output().map_err(|e| {
        CoreError::WslError(format!(
            "failed waiting for agent staging in '{distro}': {e}"
        ))
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(CoreError::WslError(format!(
            "staging agent into '{distro}' failed ({}): {}",
            output.status,
            if stderr.is_empty() {
                "no stderr"
            } else {
                &stderr
            }
        )));
    }

    Ok(remote_agent_path.to_string())
}

#[derive(Debug, Default)]
struct PipeSharedState {
    ready: bool,
    protocol_version: Option<u32>,
    agent_version: Option<String>,
    latest_snapshot: Option<WslDistroSnapshot>,
    last_error: Option<String>,
    last_stderr: Option<String>,
    last_pong_seq: Option<u64>,
    pending_actions: HashMap<u64, Sender<ActionOutcome>>,
}

/// Single persistent bidirectional JSONL pipe connected to one running WSL distro's `radar-wsl-agent`.
pub struct DistroPipe {
    distro: String,
    child: Child,
    stdin: Option<ChildStdin>,
    shared: Arc<Mutex<PipeSharedState>>,
    alive: Arc<AtomicBool>,
    stdout_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for DistroPipe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DistroPipe")
            .field("distro", &self.distro)
            .field("alive", &self.alive.load(Ordering::Relaxed))
            .finish()
    }
}

impl DistroPipe {
    /// Launch a persistent `wsl.exe -d <distro> --exec <remote_agent_path>` pipe with `CREATE_NO_WINDOW`.
    pub fn spawn_wsl(
        distro: &str,
        remote_agent_path: &str,
        poll_interval_ms: u64,
    ) -> Result<Self, CoreError> {
        let mut cmd = Command::new("wsl.exe");
        apply_no_window(&mut cmd);
        cmd.args([
            "-d",
            distro,
            "--exec",
            remote_agent_path,
            "--interval-ms",
            &poll_interval_ms.to_string(),
            "--distro",
            distro,
        ]);
        Self::spawn_command(distro, cmd, poll_interval_ms)
    }

    /// Spawn a persistent JSONL agent pipe from an arbitrary [`Command`] (used by [`Self::spawn_wsl`]
    /// and directly in Linux integration tests against the compiled `radar-wsl-agent` binary).
    pub fn spawn_command(
        distro: impl Into<String>,
        mut cmd: Command,
        poll_interval_ms: u64,
    ) -> Result<Self, CoreError> {
        let distro = distro.into();
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| {
            CoreError::WslError(format!("failed to spawn WSL agent pipe for '{distro}': {e}"))
        })?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| {
            CoreError::WslError(format!("failed to capture stdout pipe for '{distro}'"))
        })?;
        let stderr = child.stderr.take();

        let shared = Arc::new(Mutex::new(PipeSharedState::default()));
        let alive = Arc::new(AtomicBool::new(true));

        let shared_out = Arc::clone(&shared);
        let alive_out = Arc::clone(&alive);
        let distro_out = distro.clone();
        let stdout_thread = match thread::Builder::new()
            .name(format!("wsl-pipe-out-{distro}"))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            match decode_jsonl::<AgentEvent>(trimmed) {
                                Ok(event) => handle_agent_event(&shared_out, &distro_out, event),
                                Err(err) => {
                                    if let Ok(mut guard) = shared_out.lock() {
                                        guard.last_error =
                                            Some(format!("invalid agent JSONL: {err}"));
                                    }
                                }
                            }
                        }
                    }
                }

                alive_out.store(false, Ordering::Release);
                if let Ok(mut guard) = shared_out.lock() {
                    let pending = std::mem::take(&mut guard.pending_actions);
                    for (_, tx) in pending {
                        let _ = tx.send(ActionOutcome::failure(format!(
                            "WSL agent pipe for '{distro_out}' closed before action completed"
                        )));
                    }
                }
            }) {
            Ok(handle) => Some(handle),
            Err(err) => {
                drop(stdin);
                let _ = child.kill();
                let _ = child.wait();
                return Err(CoreError::WslError(format!(
                    "failed to spawn stdout reader thread for '{distro}': {err}"
                )));
            }
        };

        let stderr_thread = stderr.and_then(|err_pipe| {
            let shared_err = Arc::clone(&shared);
            thread::Builder::new()
                .name(format!("wsl-pipe-err-{distro}"))
                .spawn(move || {
                    let mut reader = BufReader::new(err_pipe);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let trimmed = line.trim();
                                if !trimmed.is_empty() {
                                    if let Ok(mut guard) = shared_err.lock() {
                                        guard.last_stderr = Some(trimmed.to_string());
                                    }
                                }
                            }
                        }
                    }
                })
                .ok()
        });

        let mut pipe = Self {
            distro,
            child,
            stdin,
            shared,
            alive,
            stdout_thread,
            stderr_thread,
        };

        // Push initial interval and trigger an immediate first snapshot over the open pipe.
        let _ = pipe.send_command(&AgentCommand::SetInterval {
            interval_ms: poll_interval_ms,
        });
        let _ = pipe.send_command(&AgentCommand::Snapshot);

        Ok(pipe)
    }

    pub fn distro(&self) -> &str {
        &self.distro
    }

    pub fn is_ready(&self) -> bool {
        self.shared.lock().map(|g| g.ready).unwrap_or(false)
    }

    pub fn protocol_version(&self) -> Option<u32> {
        self.shared.lock().ok().and_then(|g| g.protocol_version)
    }

    pub fn agent_version(&self) -> Option<String> {
        self.shared
            .lock()
            .ok()
            .and_then(|g| g.agent_version.clone())
    }

    pub fn last_pong_seq(&self) -> Option<u64> {
        self.shared.lock().ok().and_then(|g| g.last_pong_seq)
    }

    pub fn last_error(&self) -> Option<String> {
        self.shared
            .lock()
            .ok()
            .and_then(|g| g.last_error.clone().or_else(|| g.last_stderr.clone()))
    }

    /// Check whether the background reader and child process are still running.
    pub fn poll_alive(&mut self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        match self.child.try_wait() {
            Ok(Some(_)) => {
                self.alive.store(false, Ordering::Release);
                false
            }
            Ok(None) => true,
            Err(_) => {
                self.alive.store(false, Ordering::Release);
                false
            }
        }
    }

    /// Clone the latest snapshot emitted by the agent background reader thread.
    pub fn latest_snapshot(&self) -> Option<WslDistroSnapshot> {
        self.shared
            .lock()
            .ok()
            .and_then(|g| g.latest_snapshot.clone())
    }

    /// Look up the Unix socket path of a container from the latest cached snapshot.
    pub fn lookup_container_socket(&self, container_id: &str) -> Option<String> {
        let guard = self.shared.lock().ok()?;
        let snap = guard.latest_snapshot.as_ref()?;
        snap.containers
            .iter()
            .find(|c| c.id == container_id || c.short_id == container_id)
            .and_then(|c| c.socket_path.clone())
    }

    /// Write a single JSONL [`AgentCommand`] over the already-open stdin pipe.
    pub fn send_command(&mut self, cmd: &AgentCommand) -> Result<(), CoreError> {
        if !self.alive.load(Ordering::Acquire) {
            return Err(CoreError::WslError(format!(
                "WSL agent pipe for '{}' is closed",
                self.distro
            )));
        }

        let encoded = encode_jsonl(cmd).map_err(|e| CoreError::Protocol(e.to_string()))?;
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(CoreError::WslError(format!(
                "WSL agent stdin for '{}' is already closed",
                self.distro
            )));
        };

        if let Err(err) = writeln!(stdin, "{encoded}").and_then(|()| stdin.flush()) {
            self.alive.store(false, Ordering::Release);
            return Err(CoreError::WslError(format!(
                "failed writing command to WSL pipe '{}': {err}",
                self.distro
            )));
        }

        Ok(())
    }

    /// Send an action command carrying `request_id` over the persistent stdin pipe and wait
    /// up to `timeout` for the matching `AgentEvent::ActionResult`.
    pub fn execute_action(
        &mut self,
        request_id: u64,
        cmd: &AgentCommand,
        timeout: Duration,
    ) -> Result<ActionOutcome, CoreError> {
        let (tx, rx) = bounded(1);
        {
            let mut guard = self
                .shared
                .lock()
                .map_err(|_| CoreError::WslError("WSL pipe state mutex poisoned".into()))?;
            guard.pending_actions.insert(request_id, tx);
        }

        if let Err(err) = self.send_command(cmd) {
            if let Ok(mut guard) = self.shared.lock() {
                guard.pending_actions.remove(&request_id);
            }
            return Err(err);
        }

        match rx.recv_timeout(timeout) {
            Ok(outcome) => Ok(outcome),
            Err(_) => {
                if let Ok(mut guard) = self.shared.lock() {
                    guard.pending_actions.remove(&request_id);
                }
                Err(CoreError::WslError(format!(
                    "timed out waiting for WSL action response in '{}'",
                    self.distro
                )))
            }
        }
    }

    /// Gracefully shut down the persistent agent pipe and reap the child process cleanly.
    pub fn shutdown(&mut self) {
        if self.stdin.is_some() {
            let _ = self.send_command(&AgentCommand::Shutdown);
            // Drop stdin immediately so the agent sees EOF even if busy.
            self.stdin = None;
        }

        let deadline = Instant::now() + Duration::from_millis(300);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }

        self.alive.store(false, Ordering::Release);

        if let Some(handle) = self.stdout_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DistroPipe {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_agent_event(shared: &Arc<Mutex<PipeSharedState>>, distro: &str, event: AgentEvent) {
    let Ok(mut guard) = shared.lock() else {
        return;
    };

    match event {
        AgentEvent::Ready {
            protocol_version,
            agent_version,
            ..
        } => {
            guard.ready = true;
            guard.protocol_version = Some(protocol_version);
            guard.agent_version = Some(agent_version);
        }
        AgentEvent::Snapshot(mut snap) => {
            if snap.distro.is_empty() {
                snap.distro = distro.to_string();
            }
            guard.latest_snapshot = Some(snap);
        }
        AgentEvent::ActionResult {
            request_id,
            ok,
            message,
            affected_pids,
        } => {
            if let Some(tx) = guard.pending_actions.remove(&request_id) {
                let _ = tx.send(ActionOutcome {
                    ok,
                    message,
                    affected_pids,
                });
            }
        }
        AgentEvent::Pong { seq } => {
            guard.last_pong_seq = Some(seq);
        }
        AgentEvent::Error { message } => {
            guard.last_error = Some(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::{ContainerActionKind, ContainerRuntime, WSL_PROTOCOL_VERSION};

    #[test]
    #[cfg(unix)]
    fn distro_pipe_streams_jsonl_events_and_executes_actions_over_single_pipe() {
        // Minimal POSIX shell script speaking the exact radar-core JSONL protocol over stdin/stdout.
        let script = r#"
printf '{"event":"ready","protocol_version":1,"distro":"Ubuntu-24.04","agent_version":"0.1.0"}\n'
while IFS= read -r line; do
  case "$line" in
    *'"cmd":"snapshot"'*)
      printf '{"event":"snapshot","distro":"Ubuntu-24.04","collected_at_ms":1730000000000,"processes":[],"containers":[],"docker_available":true,"podman_available":false,"hostname":"wsl-box","kernel_version":"6.6.36-microsoft-standard-WSL2"}\n'
      ;;
    *'"cmd":"ping"'*)
      printf '{"event":"pong","seq":7}\n'
      ;;
    *'"cmd":"container_action"'*)
      printf '{"event":"action_result","request_id":11,"ok":true,"message":"Container stopped","affected_pids":[]}\n'
      ;;
    *'"cmd":"shutdown"'*)
      exit 0
      ;;
  esac
done
"#;

        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]);

        let mut pipe =
            DistroPipe::spawn_command("Ubuntu-24.04", cmd, 1_500).expect("spawn pipe");

        // Wait briefly for Ready + initial Snapshot triggered by spawn_command.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if pipe.is_ready() && pipe.latest_snapshot().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }

        assert!(pipe.is_ready(), "pipe should become ready");
        assert_eq!(pipe.protocol_version(), Some(WSL_PROTOCOL_VERSION));
        assert_eq!(pipe.agent_version().as_deref(), Some("0.1.0"));
        assert!(pipe.poll_alive());

        let snap = pipe.latest_snapshot().expect("initial snapshot received");
        assert_eq!(snap.distro, "Ubuntu-24.04");
        assert!(snap.docker_available);
        assert_eq!(snap.hostname.as_deref(), Some("wsl-box"));

        pipe.send_command(&AgentCommand::Ping { seq: 7 })
            .expect("send ping");
        let ping_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < ping_deadline && pipe.last_pong_seq() != Some(7) {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(pipe.last_pong_seq(), Some(7));

        let outcome = pipe
            .execute_action(
                11,
                &AgentCommand::ContainerAction {
                    request_id: 11,
                    runtime: ContainerRuntime::Docker,
                    container_id: "deadbeef1234".into(),
                    action: ContainerActionKind::Stop,
                    socket_path: None,
                },
                Duration::from_secs(3),
            )
            .expect("container action response");
        assert!(outcome.ok);
        assert_eq!(outcome.message, "Container stopped");

        pipe.shutdown();
        assert!(!pipe.poll_alive());
    }

    #[test]
    fn guest_path_staging_returns_path_without_invoking_wsl() {
        let src = AgentBinarySource::GuestPath("/opt/custom/radar-wsl-agent".into());
        let resolved =
            stage_agent_binary("Ubuntu-24.04", &src, DEFAULT_REMOTE_AGENT_PATH).expect("guest path");
        assert_eq!(resolved, "/opt/custom/radar-wsl-agent");
    }
}
