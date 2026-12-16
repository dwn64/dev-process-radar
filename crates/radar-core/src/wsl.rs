//! WSL2 IPC JSONL protocol types and container models shared between
//! `radar-wsl-agent` (Linux guest) and `radar-wsl-host` (Windows host).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::{ProcessInfo, Protocol};

/// Wire protocol version negotiated via [`AgentEvent::Ready`].
pub const WSL_PROTOCOL_VERSION: u32 = 1;

/// Container runtime backing a discovered container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRuntime {
    Docker,
    Podman,
}

impl fmt::Display for ContainerRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContainerRuntime::Docker => f.write_str("Docker"),
            ContainerRuntime::Podman => f.write_str("Podman"),
        }
    }
}

/// Normalized lifecycle state of a Docker or Podman container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerState {
    Running,
    Paused,
    Restarting,
    Exited,
    Created,
    Dead,
    #[default]
    Unknown,
}

impl ContainerState {
    /// Parse a Docker/Podman lowercase state string (e.g. `"running"`, `"exited"`).
    pub fn from_engine_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "running" => ContainerState::Running,
            "paused" => ContainerState::Paused,
            "restarting" => ContainerState::Restarting,
            "exited" | "stopped" => ContainerState::Exited,
            "created" => ContainerState::Created,
            "dead" => ContainerState::Dead,
            _ => ContainerState::Unknown,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self, ContainerState::Running)
    }
}

impl fmt::Display for ContainerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContainerState::Running => f.write_str("Running"),
            ContainerState::Paused => f.write_str("Paused"),
            ContainerState::Restarting => f.write_str("Restarting"),
            ContainerState::Exited => f.write_str("Exited"),
            ContainerState::Created => f.write_str("Created"),
            ContainerState::Dead => f.write_str("Dead"),
            ContainerState::Unknown => f.write_str("Unknown"),
        }
    }
}

/// Lifecycle operation requested for a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerActionKind {
    Start,
    Stop,
    Restart,
    Kill,
}

impl fmt::Display for ContainerActionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContainerActionKind::Start => f.write_str("start"),
            ContainerActionKind::Stop => f.write_str("stop"),
            ContainerActionKind::Restart => f.write_str("restart"),
            ContainerActionKind::Kill => f.write_str("kill"),
        }
    }
}

/// Published or exposed port mapping on a container.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PortMapping {
    pub host_ip: Option<String>,
    pub host_port: Option<u16>,
    pub container_port: u16,
    pub protocol: Protocol,
}

impl PortMapping {
    pub fn display_compact(&self) -> String {
        match self.host_port {
            Some(hp) if hp == self.container_port => format!(":{hp}/{}", self.protocol),
            Some(hp) => format!(":{hp}->{}/{}", self.container_port, self.protocol),
            None => format!("{}/{}", self.container_port, self.protocol),
        }
    }
}

/// Metadata for a single Docker or Podman container discovered inside WSL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerInfo {
    /// Full 64-char container ID.
    pub id: String,
    /// Short 12-char container ID for display.
    pub short_id: String,
    /// Human-readable container name (without leading `/`).
    pub name: String,
    /// Image reference, e.g. `"postgres:16-alpine"`.
    pub image: String,
    pub runtime: ContainerRuntime,
    pub state: ContainerState,
    /// Engine status string, e.g. `"Up 3 hours"` or `"Exited (0) 20 minutes ago"`.
    pub status: String,
    #[serde(default)]
    pub ports: Vec<PortMapping>,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    pub created_at_ms: Option<u64>,
    /// WSL distro name where this container engine runs.
    pub distro: String,
    /// Unix socket path where this container was discovered (e.g. `"/var/run/docker.sock"`).
    #[serde(default)]
    pub socket_path: Option<String>,
}

/// Complete point-in-time snapshot reported by a single WSL distribution's `radar-wsl-agent`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WslDistroSnapshot {
    pub distro: String,
    pub collected_at_ms: u64,
    #[serde(default)]
    pub processes: Vec<ProcessInfo>,
    #[serde(default)]
    pub containers: Vec<ContainerInfo>,
    #[serde(default)]
    pub docker_available: bool,
    #[serde(default)]
    pub podman_available: bool,
    pub hostname: Option<String>,
    pub kernel_version: Option<String>,
}

/// Commands sent from the Windows host (`radar-wsl-host`) to the Linux guest (`radar-wsl-agent`)
/// as newline-delimited JSON on stdin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum AgentCommand {
    /// Request an immediate snapshot outside the normal polling interval.
    Snapshot,
    /// Update the periodic polling interval in milliseconds (clamped by agent).
    SetInterval { interval_ms: u64 },
    /// Terminate a Linux process (and optionally its subtree).
    KillProcess {
        request_id: u64,
        pid: u32,
        /// `/proc/<pid>/stat` field 22 (`starttime`) for PID-reuse verification (`0` = skip).
        start_time_ticks: u64,
        /// `false` sends `SIGTERM`, `true` sends `SIGKILL`.
        force: bool,
        /// `true` terminates the entire descendant tree bottom-up.
        tree: bool,
    },
    /// Execute a lifecycle operation against a Docker or Podman container.
    ContainerAction {
        request_id: u64,
        runtime: ContainerRuntime,
        container_id: String,
        action: ContainerActionKind,
        /// Optional socket override (if omitted, agent resolves default socket for `runtime`).
        #[serde(default)]
        socket_path: Option<String>,
    },
    /// Keepalive ping.
    Ping { seq: u64 },
    /// Cleanly exit the persistent agent loop.
    Shutdown,
}

/// Events emitted by the Linux guest (`radar-wsl-agent`) to the Windows host (`radar-wsl-host`)
/// as newline-delimited JSON on stdout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AgentEvent {
    /// Emitted once immediately after agent startup.
    Ready {
        protocol_version: u32,
        distro: String,
        agent_version: String,
    },
    /// Periodic or on-demand process + container snapshot.
    Snapshot(WslDistroSnapshot),
    /// Result of an [`AgentCommand::KillProcess`] or [`AgentCommand::ContainerAction`].
    ActionResult {
        request_id: u64,
        ok: bool,
        message: String,
        #[serde(default)]
        affected_pids: Vec<u32>,
    },
    /// Response to [`AgentCommand::Ping`].
    Pong { seq: u64 },
    /// Non-fatal error or diagnostic message.
    Error { message: String },
}

/// Outcome of reading a bounded line from a buffered stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineRead {
    /// Clean EOF reached with zero bytes read for the next line.
    Eof,
    /// A full line (up to `max_bytes`) was read into the destination buffer.
    Line,
    /// The line exceeded `max_bytes`; excess bytes up to the next `\n` (or EOF) were discarded.
    TooLong,
}

/// Read a single `\n`-delimited line from `reader` into `out` enforcing a strict `max_bytes` cap.
///
/// When a line exceeds `max_bytes`, `out` is cleared and all remaining bytes until `\n` or EOF
/// are drained without allocating unbounded memory, keeping subsequent reads synchronized.
pub fn read_limited_line<R: std::io::BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<LineRead> {
    out.clear();
    let mut overflowed = false;

    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            if overflowed {
                return Ok(LineRead::TooLong);
            }
            return Ok(if out.is_empty() {
                LineRead::Eof
            } else {
                LineRead::Line
            });
        }

        let newline_pos = avail.iter().position(|&b| b == b'\n');
        let take_len = newline_pos.map_or(avail.len(), |idx| idx + 1);

        if !overflowed {
            if out.len().saturating_add(take_len) <= max_bytes {
                out.extend_from_slice(&avail[..take_len]);
            } else {
                overflowed = true;
                out.clear();
            }
        }

        reader.consume(take_len);

        if newline_pos.is_some() {
            return Ok(if overflowed {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
    }
}

/// Serialize a protocol message into a single JSONL line (without trailing newline).
pub fn encode_jsonl<T: Serialize>(value: &T) -> Result<String, serde_json::Error> {
    serde_json::to_string(value)
}

/// Deserialize a single JSONL line into a protocol message.
pub fn decode_jsonl<T: for<'de> Deserialize<'de>>(line: &str) -> Result<T, serde_json::Error> {
    serde_json::from_str(line.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_agent_command_and_event_jsonl() {
        let cmd = AgentCommand::KillProcess {
            request_id: 7,
            pid: 4242,
            start_time_ticks: 998_877,
            force: false,
            tree: true,
        };
        let encoded = encode_jsonl(&cmd).expect("encode command");
        assert!(!encoded.contains('\n'));
        assert!(encoded.contains("\"cmd\":\"kill_process\""));
        let decoded: AgentCommand = decode_jsonl(&format!("{encoded}\n")).expect("decode command");
        assert_eq!(decoded, cmd);

        let evt = AgentEvent::Ready {
            protocol_version: WSL_PROTOCOL_VERSION,
            distro: "Ubuntu-24.04".into(),
            agent_version: "0.1.0".into(),
        };
        let evt_line = encode_jsonl(&evt).expect("encode event");
        let evt_dec: AgentEvent = decode_jsonl(&evt_line).expect("decode event");
        assert_eq!(evt_dec, evt);
    }

    #[test]
    fn parses_container_states_and_formats_ports() {
        assert_eq!(ContainerState::from_engine_str("running"), ContainerState::Running);
        assert_eq!(ContainerState::from_engine_str("Exited"), ContainerState::Exited);
        assert_eq!(ContainerState::from_engine_str("stopped"), ContainerState::Exited);
        assert_eq!(ContainerState::from_engine_str("weird"), ContainerState::Unknown);

        let same = PortMapping {
            host_ip: Some("0.0.0.0".into()),
            host_port: Some(5432),
            container_port: 5432,
            protocol: Protocol::Tcp,
        };
        assert_eq!(same.display_compact(), ":5432/tcp");

        let mapped = PortMapping {
            host_ip: Some("127.0.0.1".into()),
            host_port: Some(8080),
            container_port: 80,
            protocol: Protocol::Tcp,
        };
        assert_eq!(mapped.display_compact(), ":8080->80/tcp");
    }

    #[test]
    fn read_limited_line_bounds_oversized_lines_and_recovers_on_next_line() {
        let input = b"ok1\n0123456789abcdef\nok2";
        let mut reader = std::io::BufReader::with_capacity(4, &input[..]);
        let mut buf = Vec::new();

        assert_eq!(read_limited_line(&mut reader, &mut buf, 10).unwrap(), LineRead::Line);
        assert_eq!(buf, b"ok1\n");

        assert_eq!(read_limited_line(&mut reader, &mut buf, 10).unwrap(), LineRead::TooLong);
        assert!(buf.is_empty());

        assert_eq!(read_limited_line(&mut reader, &mut buf, 10).unwrap(), LineRead::Line);
        assert_eq!(buf, b"ok2");

        assert_eq!(read_limited_line(&mut reader, &mut buf, 10).unwrap(), LineRead::Eof);
    }
}
