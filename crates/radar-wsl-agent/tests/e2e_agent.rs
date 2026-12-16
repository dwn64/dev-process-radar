//! End-to-end integration tests spawning the compiled `radar-wsl-agent` binary.

#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use radar_core::{
    decode_jsonl, encode_jsonl, AgentCommand, AgentEvent, ContainerActionKind, ContainerRuntime,
    ContainerState, WSL_PROTOCOL_VERSION,
};

fn read_event(reader: &mut impl BufRead) -> AgentEvent {
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read agent stdout line");
    assert!(n > 0, "agent exited prematurely before emitting expected event");
    decode_jsonl(&line).unwrap_or_else(|e| panic!("invalid JSONL event '{line}': {e}"))
}

fn send_cmd(stdin: &mut impl Write, cmd: &AgentCommand) {
    let line = encode_jsonl(cmd).expect("encode cmd");
    writeln!(stdin, "{line}").expect("write cmd");
    stdin.flush().expect("flush stdin");
}

#[test]
fn e2e_agent_ping_snapshot_container_action_and_shutdown() {
    let sock_path = std::env::temp_dir().join(format!(
        "radar-e2e-docker-{}-{}.sock",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_file(&sock_path);

    let listener = UnixListener::bind(&sock_path).expect("bind mock docker socket");
    let stopped = Arc::new(Mutex::new(false));
    let stopped_srv = Arc::clone(&stopped);

    // Mock Docker Engine API server handling 3 requests:
    // 1. Initial GET /containers/json?all=1 (container running)
    // 2. POST /containers/<id>/stop?t=5 (marks container stopped)
    // 3. Post-action refresh GET /containers/json?all=1 (container exited)
    let server = thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
            let mut req_line = String::new();
            if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                continue;
            }
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" || h == "\n" {
                    break;
                }
            }

            if req_line.starts_with("GET /containers/json") {
                let is_stopped = *stopped_srv.lock().unwrap();
                let (state, status) = if is_stopped {
                    ("exited", "Exited (0) 1 second ago")
                } else {
                    ("running", "Up 12 minutes")
                };
                let body = format!(
                    r#"[{{"Id":"1111222233334444555566667777888899990000aaaabbbbccccddddeeeeffff","Names":["/api-redis"],"Image":"redis:7-alpine","State":"{state}","Status":"{status}","Created":1730000100,"Ports":[{{"IP":"127.0.0.1","PrivatePort":6379,"PublicPort":6379,"Type":"tcp"}}],"Labels":{{"com.docker.compose.project":"radar","com.docker.compose.service":"cache"}}}}]"#
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            } else if req_line.contains("/stop?t=5") {
                *stopped_srv.lock().unwrap() = true;
                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n");
            }
            let _ = stream.flush();
        }
    });

    let bin = env!("CARGO_BIN_EXE_radar-wsl-agent");
    let mut child = Command::new(bin)
        .args(["--distro", "Ubuntu-24.04", "--interval-ms", "60000"])
        .env("RADAR_DOCKER_SOCK", &sock_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn radar-wsl-agent");

    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    // 1. Immediately emits Ready.
    match read_event(&mut stdout) {
        AgentEvent::Ready {
            protocol_version,
            distro,
            agent_version,
        } => {
            assert_eq!(protocol_version, WSL_PROTOCOL_VERSION);
            assert_eq!(distro, "Ubuntu-24.04");
            assert!(!agent_version.is_empty());
        }
        other => panic!("expected Ready, got {other:?}"),
    }

    // 2. Ping -> Pong.
    send_cmd(&mut stdin, &AgentCommand::Ping { seq: 42 });
    assert_eq!(read_event(&mut stdout), AgentEvent::Pong { seq: 42 });

    // 3. Snapshot (RefreshNow) -> Snapshot containing live processes + mock Docker container.
    send_cmd(&mut stdin, &AgentCommand::Snapshot);
    let snap = match read_event(&mut stdout) {
        AgentEvent::Snapshot(s) => s,
        other => panic!("expected Snapshot, got {other:?}"),
    };
    assert_eq!(snap.distro, "Ubuntu-24.04");
    assert!(snap.collected_at_ms > 0);
    assert!(snap.docker_available);
    assert!(!snap.processes.is_empty());
    // Must discover our test runner process in live /proc.
    assert!(snap.processes.iter().any(|p| p.pid == std::process::id()));
    assert_eq!(snap.containers.len(), 1);
    assert_eq!(snap.containers[0].name, "api-redis");
    assert_eq!(snap.containers[0].state, ContainerState::Running);

    // 4. ContainerAction Stop -> ActionResult(ok=true) + immediate refreshed Snapshot(Exited).
    send_cmd(
        &mut stdin,
        &AgentCommand::ContainerAction {
            request_id: 99,
            runtime: ContainerRuntime::Docker,
            container_id: snap.containers[0].id.clone(),
            action: ContainerActionKind::Stop,
            socket_path: snap.containers[0].socket_path.clone(),
        },
    );
    match read_event(&mut stdout) {
        AgentEvent::ActionResult {
            request_id,
            ok,
            message,
            ..
        } => {
            assert_eq!(request_id, 99);
            assert!(ok, "expected stop ok, got: {message}");
        }
        other => panic!("expected ActionResult, got {other:?}"),
    }
    let snap_after = match read_event(&mut stdout) {
        AgentEvent::Snapshot(s) => s,
        other => panic!("expected refreshed Snapshot after action, got {other:?}"),
    };
    assert_eq!(snap_after.containers.len(), 1);
    assert_eq!(snap_after.containers[0].state, ContainerState::Exited);

    // 5. Shutdown -> clean exit 0.
    send_cmd(&mut stdin, &AgentCommand::Shutdown);
    let status = child.wait().expect("wait agent");
    assert!(status.success(), "agent did not exit cleanly: {status}");

    server.join().expect("join mock server");
    let _ = std::fs::remove_file(&sock_path);
}

#[test]
fn e2e_agent_exits_cleanly_on_stdin_eof() {
    let bin = env!("CARGO_BIN_EXE_radar-wsl-agent");
    let mut child = Command::new(bin)
        .args(["--distro", "Debian", "--interval-ms", "60000"])
        .env("RADAR_DOCKER_SOCK", "/tmp/nonexistent-radar-eof.sock")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn radar-wsl-agent");

    let stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    let evt = read_event(&mut stdout);
    assert!(matches!(evt, AgentEvent::Ready { .. }));

    // Drop stdin to simulate host crash / EOF -> agent must exit promptly without hanging.
    drop(stdin);
    let status = child.wait().expect("wait agent on EOF");
    assert!(status.success(), "agent should exit 0 on stdin EOF");
}
