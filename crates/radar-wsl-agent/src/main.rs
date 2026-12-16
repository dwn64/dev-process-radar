//! Static Linux (`x86_64-unknown-linux-musl`) guest agent executed inside running WSL2 distros.
//!
//! Communicates with `radar-wsl-host` via newline-delimited JSON (JSONL) over stdin/stdout:
//! - Emits `AgentEvent::Ready` immediately upon startup.
//! - Runs a dedicated stdin reader thread so `EOF` (host closed/crashed) or `Shutdown` exits
//!   immediately without ever keeping a WSL2 distro awake.
//! - Collects `/proc` processes + CPU/RSS deltas + `/proc/net/{tcp,tcp6,udp,udp6}` listening ports.
//! - Queries Docker and Podman directly over Unix domain sockets (zero CLI shelling).
//! - Executes PID-reuse-guarded `SIGTERM`/`SIGKILL` single & tree kills and container lifecycle actions.

mod actions;
mod containers;
mod procfs;

use std::io::{self, BufReader, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use radar_core::{
    decode_jsonl, encode_jsonl, read_limited_line, AgentCommand, AgentEvent, LineRead,
    WslDistroSnapshot, WSL_PROTOCOL_VERSION,
};

use crate::actions::kill_process;
use crate::containers::{collect_containers, execute_container_action};
use crate::procfs::ProcCollector;

const DEFAULT_INTERVAL_MS: u64 = 1_500;
const MIN_INTERVAL_MS: u64 = 250;
const MAX_INTERVAL_MS: u64 = 60_000;
const MAX_AGENT_STDIN_LINE_BYTES: usize = 256 * 1024;

enum StdinMsg {
    Command(AgentCommand),
    ParseError(String),
    Eof,
}

#[derive(Debug)]
struct AgentArgs {
    distro: String,
    interval_ms: u64,
}

fn parse_args() -> AgentArgs {
    let mut distro = std::env::var("WSL_DISTRO_NAME").unwrap_or_else(|_| "Linux".to_string());
    let mut interval_ms = DEFAULT_INTERVAL_MS;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--interval-ms" => {
                if let Some(val) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                    interval_ms = clamp_interval_ms(val);
                }
            }
            "--distro" => {
                if let Some(val) = args.next().filter(|s| !s.trim().is_empty()) {
                    distro = val;
                }
            }
            other => {
                if let Some(val) = other
                    .strip_prefix("--interval-ms=")
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    interval_ms = clamp_interval_ms(val);
                } else if let Some(val) = other
                    .strip_prefix("--distro=")
                    .filter(|s| !s.trim().is_empty())
                {
                    distro = val.to_string();
                }
            }
        }
    }

    AgentArgs {
        distro,
        interval_ms,
    }
}

fn clamp_interval_ms(ms: u64) -> u64 {
    ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS)
}

fn emit_event(stdout: &mut impl Write, event: &AgentEvent) -> io::Result<()> {
    let line = encode_jsonl(event).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    writeln!(stdout, "{line}")?;
    stdout.flush()
}

fn collect_snapshot(collector: &mut ProcCollector) -> WslDistroSnapshot {
    let processes = collector.collect_processes();
    let container_data = collect_containers(collector.distro());

    WslDistroSnapshot {
        distro: collector.distro().to_string(),
        collected_at_ms: ProcCollector::now_unix_ms(),
        processes,
        containers: container_data.containers,
        docker_available: container_data.docker_available,
        podman_available: container_data.podman_available,
        hostname: ProcCollector::hostname(),
        kernel_version: ProcCollector::kernel_version(),
    }
}

fn spawn_stdin_reader() -> mpsc::Receiver<StdinMsg> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let stdin = io::stdin();
        let mut locked = BufReader::new(stdin.lock());
        let mut line_buf = Vec::new();
        loop {
            match read_limited_line(&mut locked, &mut line_buf, MAX_AGENT_STDIN_LINE_BYTES) {
                Ok(LineRead::Eof) | Err(_) => {
                    let _ = tx.send(StdinMsg::Eof);
                    break;
                }
                Ok(LineRead::TooLong) => {
                    if tx
                        .send(StdinMsg::ParseError(format!(
                            "command JSONL line exceeded {MAX_AGENT_STDIN_LINE_BYTES} byte limit"
                        )))
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(LineRead::Line) => {
                    let msg = match std::str::from_utf8(&line_buf) {
                        Ok(s) => {
                            let trimmed = s.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            match decode_jsonl::<AgentCommand>(trimmed) {
                                Ok(cmd) => StdinMsg::Command(cmd),
                                Err(err) => {
                                    StdinMsg::ParseError(format!("invalid command JSONL: {err}"))
                                }
                            }
                        }
                        Err(err) => {
                            StdinMsg::ParseError(format!("invalid UTF-8 command line: {err}"))
                        }
                    };
                    let is_shutdown = matches!(msg, StdinMsg::Command(AgentCommand::Shutdown));
                    if tx.send(msg).is_err() || is_shutdown {
                        break;
                    }
                }
            }
        }
    });
    rx
}

fn main() -> io::Result<()> {
    let args = parse_args();
    let mut collector = ProcCollector::new(args.distro.clone());
    let mut interval = Duration::from_millis(args.interval_ms);
    let mut stdout = io::BufWriter::new(io::stdout().lock());

    emit_event(
        &mut stdout,
        &AgentEvent::Ready {
            protocol_version: WSL_PROTOCOL_VERSION,
            distro: args.distro.clone(),
            agent_version: env!("CARGO_PKG_VERSION").to_string(),
        },
    )?;

    let rx = spawn_stdin_reader();
    let mut next_tick = Instant::now() + interval;

    loop {
        let wait = next_tick.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(StdinMsg::Eof) => break,
            Ok(StdinMsg::ParseError(message)) => {
                if emit_event(&mut stdout, &AgentEvent::Error { message }).is_err() {
                    break;
                }
            }
            Ok(StdinMsg::Command(cmd)) => match cmd {
                AgentCommand::Ping { seq } => {
                    if emit_event(&mut stdout, &AgentEvent::Pong { seq }).is_err() {
                        break;
                    }
                }
                AgentCommand::Snapshot => {
                    let snap = collect_snapshot(&mut collector);
                    if emit_event(&mut stdout, &AgentEvent::Snapshot(snap)).is_err() {
                        break;
                    }
                    next_tick = Instant::now() + interval;
                }
                AgentCommand::SetInterval { interval_ms } => {
                    interval = Duration::from_millis(clamp_interval_ms(interval_ms));
                    next_tick = Instant::now() + interval;
                }
                AgentCommand::KillProcess {
                    request_id,
                    pid,
                    start_time_ticks,
                    force,
                    tree,
                } => {
                    let res = kill_process(collector.distro(), pid, start_time_ticks, force, tree);
                    let event = AgentEvent::ActionResult {
                        request_id,
                        ok: res.ok,
                        message: res.message,
                        affected_pids: res.affected_pids,
                    };
                    if emit_event(&mut stdout, &event).is_err() {
                        break;
                    }
                    // Immediately push refreshed snapshot after action.
                    let snap = collect_snapshot(&mut collector);
                    if emit_event(&mut stdout, &AgentEvent::Snapshot(snap)).is_err() {
                        break;
                    }
                    next_tick = Instant::now() + interval;
                }
                AgentCommand::ContainerAction {
                    request_id,
                    runtime,
                    container_id,
                    action,
                    socket_path,
                } => {
                    let event = match execute_container_action(
                        runtime,
                        &container_id,
                        action,
                        socket_path.as_deref(),
                    ) {
                        Ok(message) => AgentEvent::ActionResult {
                            request_id,
                            ok: true,
                            message,
                            affected_pids: Vec::new(),
                        },
                        Err(message) => AgentEvent::ActionResult {
                            request_id,
                            ok: false,
                            message,
                            affected_pids: Vec::new(),
                        },
                    };
                    if emit_event(&mut stdout, &event).is_err() {
                        break;
                    }
                    // Immediately push refreshed snapshot after container action.
                    let snap = collect_snapshot(&mut collector);
                    if emit_event(&mut stdout, &AgentEvent::Snapshot(snap)).is_err() {
                        break;
                    }
                    next_tick = Instant::now() + interval;
                }
                AgentCommand::Shutdown => break,
            },
            Err(RecvTimeoutError::Timeout) => {
                let snap = collect_snapshot(&mut collector);
                if emit_event(&mut stdout, &AgentEvent::Snapshot(snap)).is_err() {
                    break;
                }
                next_tick = Instant::now() + interval;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    Ok(())
}
