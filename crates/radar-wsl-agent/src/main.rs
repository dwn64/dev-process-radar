//! Static Linux (`x86_64-unknown-linux-musl`) guest agent executed inside running WSL2 distros.
//!
//! Communicates with `radar-wsl-host` via newline-delimited JSON (JSONL) over stdin/stdout.
//!
//! Phase 2 (`radar-wsl-agent`) will implement:
//! - `/proc` process & CPU/RSS/cmdline/cwd enumeration with `/proc/<pid>/stat` starttime ticks.
//! - `/proc/net/{tcp,tcp6,udp,udp6}` + `/proc/<pid>/fd` socket-inode port mapping.
//! - Direct Unix-domain-socket HTTP/1.1 client for Docker (`/var/run/docker.sock`) and Podman.
//! - Signal-based process / tree kill (`SIGTERM` / `SIGKILL`) with PID-reuse verification.

use std::io::{self, BufRead, Write};

use radar_core::{
    decode_jsonl, encode_jsonl, AgentCommand, AgentEvent, WslDistroSnapshot, WSL_PROTOCOL_VERSION,
};

fn emit_event(stdout: &mut impl Write, event: &AgentEvent) -> io::Result<()> {
    let line = encode_jsonl(event).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    writeln!(stdout, "{line}")?;
    stdout.flush()
}

fn main() -> io::Result<()> {
    let distro = std::env::var("WSL_DISTRO_NAME").unwrap_or_else(|_| "Linux".to_string());
    let stdin = io::stdin();
    let mut stdout = io::BufWriter::new(io::stdout().lock());

    emit_event(
        &mut stdout,
        &AgentEvent::Ready {
            protocol_version: WSL_PROTOCOL_VERSION,
            distro: distro.clone(),
            agent_version: env!("CARGO_PKG_VERSION").to_string(),
        },
    )?;

    // Stub JSONL command loop for Phase 2 expansion.
    for line_res in stdin.lock().lines() {
        let line = line_res?;
        if line.trim().is_empty() {
            continue;
        }
        match decode_jsonl::<AgentCommand>(&line) {
            Ok(AgentCommand::Ping { seq }) => {
                emit_event(&mut stdout, &AgentEvent::Pong { seq })?;
            }
            Ok(AgentCommand::Snapshot) => {
                // TODO(phase2-wsl-agent): Populate real /proc processes, ports, and Docker/Podman containers.
                emit_event(
                    &mut stdout,
                    &AgentEvent::Snapshot(WslDistroSnapshot {
                        distro: distro.clone(),
                        ..Default::default()
                    }),
                )?;
            }
            Ok(AgentCommand::SetInterval { .. }) => {
                // TODO(phase2-wsl-agent): Apply periodic push interval.
            }
            Ok(AgentCommand::KillProcess { request_id, .. }) => {
                emit_event(
                    &mut stdout,
                    &AgentEvent::ActionResult {
                        request_id,
                        ok: false,
                        message: "KillProcess pending Phase 2 implementation".into(),
                        affected_pids: vec![],
                    },
                )?;
            }
            Ok(AgentCommand::ContainerAction { request_id, .. }) => {
                emit_event(
                    &mut stdout,
                    &AgentEvent::ActionResult {
                        request_id,
                        ok: false,
                        message: "ContainerAction pending Phase 2 implementation".into(),
                        affected_pids: vec![],
                    },
                )?;
            }
            Ok(AgentCommand::Shutdown) => break,
            Err(err) => {
                emit_event(
                    &mut stdout,
                    &AgentEvent::Error {
                        message: format!("invalid command JSONL: {err}"),
                    },
                )?;
            }
        }
    }

    Ok(())
}
