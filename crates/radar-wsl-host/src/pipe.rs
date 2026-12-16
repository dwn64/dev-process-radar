//! Persistent single-pipe JSONL runner and Linux agent staging helper for running WSL2 distros.

use std::collections::HashMap;
use std::fmt;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Sender};
use radar_core::{
    decode_jsonl, encode_jsonl, read_limited_line, ActionOutcome, AgentCommand, AgentEvent,
    CoreError, LineRead, WslDistroSnapshot,
};

/// Sentinel instructing staging to resolve a private per-user guest path inside the distro
/// (`${XDG_CACHE_HOME:-$HOME/.cache}/dev-process-radar/radar-wsl-agent-v1`, avoiding shared `/tmp`).
pub const DEFAULT_REMOTE_AGENT_PATH: &str = "";

const MAX_AGENT_STDOUT_LINE_BYTES: usize = 16 * 1024 * 1024;
const MAX_AGENT_STDERR_LINE_BYTES: usize = 8 * 1024;
const MAX_CMD_CAPTURE_BYTES: usize = 2 * 1024 * 1024;
const STDIN_QUEUE_CAPACITY: usize = 32;
const STDIN_SEND_TIMEOUT: Duration = Duration::from_millis(250);

const FAST_CHECK_SCRIPT: &str = r#"
set -eu
if [ -n "$1" ]; then
  target="$1"
elif [ -n "${XDG_CACHE_HOME:-}" ]; then
  target="${XDG_CACHE_HOME%/}/dev-process-radar/radar-wsl-agent-v1"
elif [ -n "${HOME:-}" ]; then
  target="${HOME%/}/.cache/dev-process-radar/radar-wsl-agent-v1"
else
  target="/tmp/dev-process-radar-$(id -u)/radar-wsl-agent-v1"
fi
dir="$(dirname "$target")"
parent="$(dirname "$dir")"
[ ! -L "$parent" ] || exit 1
[ -d "$dir" ] && [ ! -L "$dir" ] && [ -O "$dir" ] || exit 1
[ -f "$target" ] && [ ! -L "$target" ] && [ -O "$target" ] && [ -x "$target" ] || exit 1
len="$(wc -c < "$target" 2>/dev/null | tr -d '[:space:]')"
[ "$len" = "$2" ] || exit 1
if command -v sha256sum >/dev/null 2>&1; then
  sum="$(sha256sum "$target" 2>/dev/null | awk '{print $1}')"
elif command -v sha256 >/dev/null 2>&1; then
  sum="$(sha256 -q "$target" 2>/dev/null)"
else
  exit 1
fi
[ "$sum" = "$3" ] || exit 1
printf '%s\n' "$target"
"#;

const SAFE_STAGE_SCRIPT: &str = r#"
set -eu
umask 077
if [ -n "$1" ]; then
  target="$1"
elif [ -n "${XDG_CACHE_HOME:-}" ]; then
  target="${XDG_CACHE_HOME%/}/dev-process-radar/radar-wsl-agent-v1"
elif [ -n "${HOME:-}" ]; then
  target="${HOME%/}/.cache/dev-process-radar/radar-wsl-agent-v1"
else
  target="/tmp/dev-process-radar-$(id -u)/radar-wsl-agent-v1"
fi
dir="$(dirname "$target")"
parent="$(dirname "$dir")"
if [ -e "$parent" ] && [ -L "$parent" ]; then exit 2; fi
if [ -e "$dir" ] && [ -L "$dir" ]; then exit 2; fi
mkdir -p "$dir"
chmod 0700 "$dir"
[ -d "$dir" ] && [ ! -L "$dir" ] && [ -O "$dir" ] || exit 2
if [ -L "$target" ]; then rm -f "$target"; fi
tmp="$(mktemp "$dir/.agent.XXXXXXXXXX")"
trap 'rm -f "$tmp"' EXIT INT TERM
cat > "$tmp"
chmod 0700 "$tmp"
mv -f "$tmp" "$target"
trap - EXIT INT TERM
printf '%s\n' "$target"
"#;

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

/// Resolve the canonical OS path to `wsl.exe` (`<System32>\wsl.exe` on Windows) so
/// `CreateProcessW` cannot be hijacked via a malicious `wsl.exe` in CWD or PATH.
pub fn system_wsl_exe_path() -> PathBuf {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buf = [0u16; 260];
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
        if len > 0 && (len as usize) < buf.len() {
            let sys_dir = String::from_utf16_lossy(&buf[..len as usize]);
            let trimmed = sys_dir.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed).join("wsl.exe");
            }
        }
        PathBuf::from(r"C:\Windows\System32\wsl.exe")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("wsl.exe")
    }
}

/// Pure-Rust FIPS 180-4 SHA-256 hex digest (zero external crates).
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let pad_len = (64 - (data.len() + 9) % 64) % 64;
    let mut msg = Vec::with_capacity(data.len() + 1 + pad_len + 8);
    msg.extend_from_slice(data);
    msg.push(0x80);
    msg.resize(msg.len() + pad_len, 0);
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        use fmt::Write as _;
        let _ = write!(hex, "{word:08x}");
    }
    hex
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

/// Spawn `cmd` and wait at most `timeout` for it to exit, returning its captured output.
///
/// Optional `stdin_bytes` are written on a helper thread so a child that never reads stdin cannot
/// block the caller. On timeout the child is killed and reaped. Reader threads are never joined
/// unconditionally: a grandchild that inherited the stdout/stderr pipe handle could otherwise keep
/// them blocked forever.
pub fn run_command_with_timeout(
    mut cmd: Command,
    stdin_bytes: Option<&[u8]>,
    timeout: Duration,
) -> Result<std::process::Output, CoreError> {
    cmd.stdin(if stdin_bytes.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            CoreError::NotFound(err.to_string())
        } else {
            CoreError::Io(format!("failed to spawn command: {err}"))
        }
    })?;

    if let (Some(bytes), Some(mut stdin)) = (stdin_bytes, child.stdin.take()) {
        let data = bytes.to_vec();
        let _ = thread::Builder::new()
            .name("radar-cmd-stdin".to_string())
            .spawn(move || {
                let _ = stdin.write_all(&data);
                let _ = stdin.flush();
                drop(stdin);
            });
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_reader = stdout_pipe.map(|pipe| {
        thread::Builder::new()
            .name("radar-cmd-stdout".to_string())
            .spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.take(MAX_CMD_CAPTURE_BYTES as u64).read_to_end(&mut buf);
                buf
            })
    });
    let stderr_reader = stderr_pipe.map(|pipe| {
        thread::Builder::new()
            .name("radar-cmd-stderr".to_string())
            .spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.take(MAX_CMD_CAPTURE_BYTES as u64).read_to_end(&mut buf);
                buf
            })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CoreError::Io(format!(
                    "command timed out after {timeout:?}"
                )));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CoreError::Io(format!("failed waiting for command: {err}")));
            }
        }
    };

    let collect = |handle: Option<std::io::Result<JoinHandle<Vec<u8>>>>| -> Vec<u8> {
        let Some(Ok(handle)) = handle else {
            return Vec::new();
        };
        let wait_deadline = Instant::now() + Duration::from_millis(100);
        while !handle.is_finished() {
            if Instant::now() >= wait_deadline {
                // Detach: a leaked grandchild may still hold the pipe handle open.
                return Vec::new();
            }
            thread::sleep(Duration::from_millis(5));
        }
        handle.join().unwrap_or_default()
    };

    let stdout = collect(stdout_reader);
    let stderr = collect(stderr_reader);

    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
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
    if remote_agent_path.contains(['\0', '\n', '\r'])
        || (!remote_agent_path.is_empty() && !remote_agent_path.starts_with('/'))
    {
        return Err(CoreError::WslError(format!(
            "remote agent path must be empty (auto-cache) or absolute POSIX path, got '{remote_agent_path}'"
        )));
    }

    let expected_len = bytes.len().to_string();
    let expected_hash = sha256_hex(bytes);
    let wsl_exe = system_wsl_exe_path();

    // Fast path: skip upload only when owner-verified non-symlink binary matches BOTH byte size and SHA-256.
    let mut check = Command::new(&wsl_exe);
    apply_no_window(&mut check);
    check.args([
        "-d",
        distro,
        "--exec",
        "/bin/sh",
        "-c",
        FAST_CHECK_SCRIPT,
        "_",
        remote_agent_path,
        &expected_len,
        &expected_hash,
    ]);

    if let Ok(output) = run_command_with_timeout(check, None, Duration::from_secs(5)) {
        if output.status.success() {
            let resolved = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if resolved.starts_with('/') && !resolved.contains(['\0', '\n', '\r']) {
                return Ok(resolved);
            }
        }
    }

    // Secure atomic staging into a private 0700 directory via mktemp + chmod 0700 + mv.
    let mut stage = Command::new(&wsl_exe);
    apply_no_window(&mut stage);
    stage.args([
        "-d",
        distro,
        "--exec",
        "/bin/sh",
        "-c",
        SAFE_STAGE_SCRIPT,
        "_",
        remote_agent_path,
    ]);

    let output = run_command_with_timeout(stage, Some(bytes), Duration::from_secs(15))
        .map_err(|e| {
            CoreError::WslError(format!("failed staging agent into '{distro}': {e}"))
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

    let resolved = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if resolved.starts_with('/') && !resolved.contains(['\0', '\n', '\r']) {
        Ok(resolved)
    } else {
        Err(CoreError::WslError(format!(
            "staging agent into '{distro}' returned invalid guest path '{resolved}'"
        )))
    }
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
    stdin_tx: Option<Sender<Vec<u8>>>,
    shared: Arc<Mutex<PipeSharedState>>,
    alive: Arc<AtomicBool>,
    stdin_done: Arc<AtomicBool>,
    stdout_done: Arc<AtomicBool>,
    stderr_done: Arc<AtomicBool>,
    stdin_thread: Option<JoinHandle<()>>,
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
        let mut cmd = Command::new(system_wsl_exe_path());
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

        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CoreError::WslError(format!(
                "failed to capture stdin pipe for '{distro}'"
            )));
        };
        let Some(stdout) = child.stdout.take() else {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            return Err(CoreError::WslError(format!(
                "failed to capture stdout pipe for '{distro}'"
            )));
        };
        let stderr = child.stderr.take();

        let shared = Arc::new(Mutex::new(PipeSharedState::default()));
        let alive = Arc::new(AtomicBool::new(true));
        let stdin_done = Arc::new(AtomicBool::new(false));
        let stdout_done = Arc::new(AtomicBool::new(false));
        let stderr_done = Arc::new(AtomicBool::new(false));

        let (stdin_tx_chan, stdin_rx_chan) = bounded::<Vec<u8>>(STDIN_QUEUE_CAPACITY);
        let alive_in = Arc::clone(&alive);
        let stdin_done_in = Arc::clone(&stdin_done);
        let stdin_thread = match thread::Builder::new()
            .name(format!("wsl-pipe-in-{distro}"))
            .spawn(move || {
                let mut stdin = stdin;
                while let Ok(payload) = stdin_rx_chan.recv() {
                    if stdin.write_all(&payload).is_err() || stdin.flush().is_err() {
                        alive_in.store(false, Ordering::Release);
                        break;
                    }
                }
                drop(stdin);
                stdin_done_in.store(true, Ordering::Release);
            }) {
            Ok(handle) => Some(handle),
            Err(err) => {
                drop(stdout);
                drop(stderr);
                let _ = child.kill();
                let _ = child.wait();
                return Err(CoreError::WslError(format!(
                    "failed to spawn stdin writer thread for '{distro}': {err}"
                )));
            }
        };

        let shared_out = Arc::clone(&shared);
        let alive_out = Arc::clone(&alive);
        let stdout_done_out = Arc::clone(&stdout_done);
        let distro_out = distro.clone();
        let stdout_thread = match thread::Builder::new()
            .name(format!("wsl-pipe-out-{distro}"))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line_buf = Vec::new();
                loop {
                    match read_limited_line(&mut reader, &mut line_buf, MAX_AGENT_STDOUT_LINE_BYTES)
                    {
                        Ok(LineRead::Eof) | Err(_) => break,
                        Ok(LineRead::TooLong) => {
                            if let Ok(mut guard) = shared_out.lock() {
                                guard.last_error = Some(format!(
                                    "agent JSONL line exceeded {MAX_AGENT_STDOUT_LINE_BYTES} byte limit"
                                ));
                            }
                        }
                        Ok(LineRead::Line) => {
                            let Ok(text) = std::str::from_utf8(&line_buf) else {
                                if let Ok(mut guard) = shared_out.lock() {
                                    guard.last_error = Some("invalid UTF-8 agent JSONL".into());
                                }
                                continue;
                            };
                            let trimmed = text.trim();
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
                stdout_done_out.store(true, Ordering::Release);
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
                drop(stdin_tx_chan);
                let _ = child.kill();
                let _ = child.wait();
                return Err(CoreError::WslError(format!(
                    "failed to spawn stdout reader thread for '{distro}': {err}"
                )));
            }
        };

        let stderr_thread = stderr.and_then(|err_pipe| {
            let shared_err = Arc::clone(&shared);
            let stderr_done_err = Arc::clone(&stderr_done);
            thread::Builder::new()
                .name(format!("wsl-pipe-err-{distro}"))
                .spawn(move || {
                    let mut reader = BufReader::new(err_pipe);
                    let mut line_buf = Vec::new();
                    loop {
                        match read_limited_line(
                            &mut reader,
                            &mut line_buf,
                            MAX_AGENT_STDERR_LINE_BYTES,
                        ) {
                            Ok(LineRead::Eof) | Err(_) => break,
                            Ok(LineRead::TooLong) => {
                                if let Ok(mut guard) = shared_err.lock() {
                                    guard.last_stderr =
                                        Some("agent stderr line truncated (over 8 KiB limit)".into());
                                }
                            }
                            Ok(LineRead::Line) => {
                                let text = String::from_utf8_lossy(&line_buf);
                                let trimmed = text.trim();
                                if !trimmed.is_empty() {
                                    if let Ok(mut guard) = shared_err.lock() {
                                        guard.last_stderr = Some(trimmed.to_string());
                                    }
                                }
                            }
                        }
                    }
                    stderr_done_err.store(true, Ordering::Release);
                })
                .ok()
        });
        if stderr_thread.is_none() {
            stderr_done.store(true, Ordering::Release);
        }

        let mut pipe = Self {
            distro,
            child,
            stdin_tx: Some(stdin_tx_chan),
            shared,
            alive,
            stdin_done,
            stdout_done,
            stderr_done,
            stdin_thread,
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

    /// Enqueue a single JSONL [`AgentCommand`] over the bounded writer channel without risking
    /// indefinite caller stalls if the guest stops draining stdin.
    pub fn send_command(&mut self, cmd: &AgentCommand) -> Result<(), CoreError> {
        if !self.alive.load(Ordering::Acquire) {
            return Err(CoreError::WslError(format!(
                "WSL agent pipe for '{}' is closed",
                self.distro
            )));
        }

        let encoded = encode_jsonl(cmd).map_err(|e| CoreError::Protocol(e.to_string()))?;
        let mut payload = encoded.into_bytes();
        payload.push(b'\n');

        let Some(tx) = &self.stdin_tx else {
            return Err(CoreError::WslError(format!(
                "WSL agent stdin for '{}' is already closed",
                self.distro
            )));
        };

        match tx.send_timeout(payload, STDIN_SEND_TIMEOUT) {
            Ok(()) => Ok(()),
            Err(err) => {
                self.alive.store(false, Ordering::Release);
                Err(CoreError::WslError(format!(
                    "failed writing command to WSL pipe '{}': {err}",
                    self.distro
                )))
            }
        }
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

    /// Gracefully shut down the persistent agent pipe and reap the child process with hard bounds.
    ///
    /// Never blocks indefinitely on reader-thread joins: on Windows a grandchild process can
    /// inherit the pipe handle and keep `read_line` blocked forever, so unfinished reader threads
    /// are cleanly detached after a short grace period.
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.stdin_tx.take() {
            if let Ok(encoded) = encode_jsonl(&AgentCommand::Shutdown) {
                let mut payload = encoded.into_bytes();
                payload.push(b'\n');
                // Strictly non-blocking so a stalled stdin writer can NEVER block shutdown/on_park.
                let _ = tx.try_send(payload);
            }
            drop(tx);
        }

        // 1. Wait up to 150ms for a graceful exit.
        let deadline = Instant::now() + Duration::from_millis(150);
        let mut exited = false;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => {
                    exited = true;
                    break;
                }
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                _ => break,
            }
        }

        // 2. If still alive, kill and reap with a bounded 100ms wait.
        if !exited {
            let _ = self.child.kill();
            let kill_deadline = Instant::now() + Duration::from_millis(100);
            loop {
                match self.child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < kill_deadline => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    _ => break,
                }
            }
        }

        self.alive.store(false, Ordering::Release);

        // 3. Give worker threads at most 150ms total, then detach any still-blocked threads.
        let worker_deadline = Instant::now() + Duration::from_millis(150);
        while !(self.stdout_done.load(Ordering::Acquire)
            && self.stderr_done.load(Ordering::Acquire)
            && self.stdin_done.load(Ordering::Acquire))
            && Instant::now() < worker_deadline
        {
            thread::sleep(Duration::from_millis(5));
        }

        if self.stdin_done.load(Ordering::Acquire) {
            if let Some(handle) = self.stdin_thread.take() {
                let _ = handle.join();
            }
        } else {
            drop(self.stdin_thread.take());
        }
        if self.stdout_done.load(Ordering::Acquire) {
            if let Some(handle) = self.stdout_thread.take() {
                let _ = handle.join();
            }
        } else {
            drop(self.stdout_thread.take());
        }
        if self.stderr_done.load(Ordering::Acquire) {
            if let Some(handle) = self.stderr_thread.take() {
                let _ = handle.join();
            }
        } else {
            drop(self.stderr_thread.take());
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

    #[test]
    fn sha256_hex_matches_known_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[cfg(unix)]
    #[test]
    fn staging_scripts_use_private_dir_and_verify_sha256() {
        let tmp_home = std::env::temp_dir().join(format!(
            "radar-stage-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&tmp_home);
        std::fs::create_dir_all(&tmp_home).expect("create test home");

        let payload = b"#!/bin/sh\necho ok\n";
        let len_str = payload.len().to_string();
        let hash = sha256_hex(payload);

        // 1. Safe stage script writes private 0700 file inside XDG/HOME cache dir.
        let mut stage_cmd = Command::new("/bin/sh");
        stage_cmd
            .env("HOME", &tmp_home)
            .env_remove("XDG_CACHE_HOME")
            .args(["-c", SAFE_STAGE_SCRIPT, "_", ""]);
        let out = run_command_with_timeout(stage_cmd, Some(payload), Duration::from_secs(5))
            .expect("run safe stage script");
        assert!(
            out.status.success(),
            "stage failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let installed_path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let expected_path = tmp_home
            .join(".cache/dev-process-radar/radar-wsl-agent-v1")
            .to_string_lossy()
            .into_owned();
        assert_eq!(installed_path, expected_path);

        // 2. Fast check passes when length + SHA-256 match, fails on wrong hash (even same len!).
        let mut check_ok = Command::new("/bin/sh");
        check_ok
            .env("HOME", &tmp_home)
            .env_remove("XDG_CACHE_HOME")
            .args(["-c", FAST_CHECK_SCRIPT, "_", "", &len_str, &hash]);
        let check_ok_out =
            run_command_with_timeout(check_ok, None, Duration::from_secs(5)).expect("fast check");
        assert!(check_ok_out.status.success());

        let tampered_same_len = b"#!/bin/sh\necho xx\n";
        assert_eq!(tampered_same_len.len(), payload.len());
        let bad_hash = sha256_hex(tampered_same_len);
        let mut check_bad = Command::new("/bin/sh");
        check_bad
            .env("HOME", &tmp_home)
            .env_remove("XDG_CACHE_HOME")
            .args(["-c", FAST_CHECK_SCRIPT, "_", "", &len_str, &bad_hash]);
        let check_bad_out = run_command_with_timeout(check_bad, None, Duration::from_secs(5))
            .expect("fast check mismatch");
        assert!(
            !check_bad_out.status.success(),
            "same-length tampered binary MUST fail SHA-256 verification"
        );

        let _ = std::fs::remove_dir_all(&tmp_home);
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_completes_quickly_even_when_child_ignores_stdin() {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("30");
        let mut pipe = DistroPipe::spawn_command("Ubuntu-Stalled", cmd, 1_500)
            .expect("spawn sleep child");

        let start = Instant::now();
        pipe.shutdown();
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(1),
            "shutdown should complete promptly without hanging on blocked stdin, took {elapsed:?}"
        );
    }
}
