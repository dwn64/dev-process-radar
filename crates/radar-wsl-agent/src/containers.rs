//! Pure-Rust direct Docker & Podman Unix Domain Socket HTTP/1.1 client.
//!
//! Never shells out to `docker` or `podman` CLIs and requires zero async/HTTP crates,
//! keeping the static musl binary tiny and fast.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::net::UnixStream;

use radar_core::{
    read_limited_line, ContainerActionKind, ContainerInfo, ContainerRuntime, ContainerState,
    LineRead, PortMapping, Protocol,
};
use serde::Deserialize;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
const MAX_CHUNK_LINE_BYTES: usize = 8 * 1024;
const MAX_CHUNK_TRAILER_LINES: usize = 64;
const LIST_TIMEOUT: Duration = Duration::from_millis(1_500);
const ACTION_TIMEOUT: Duration = Duration::from_secs(12);

/// Result of probing local container sockets.
#[derive(Debug, Default)]
pub struct ContainerDiscovery {
    pub containers: Vec<ContainerInfo>,
    pub docker_available: bool,
    pub podman_available: bool,
}

/// Candidate socket path paired with its expected container runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketCandidate {
    pub path: PathBuf,
    pub runtime: ContainerRuntime,
}

/// Parsed HTTP/1.1 response from a container engine socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status_code: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

/// Resolve ordered candidate Unix sockets for Docker and Podman.
///
/// If `RADAR_DOCKER_SOCK` is set (primarily for testing or custom daemon setups), ONLY that socket
/// is probed so tests remain fully hermetic.
pub fn discover_socket_candidates() -> Vec<SocketCandidate> {
    if let Ok(override_sock) = std::env::var("RADAR_DOCKER_SOCK") {
        let trimmed = override_sock.trim();
        if !trimmed.is_empty() {
            let clean = trimmed.strip_prefix("unix://").unwrap_or(trimmed);
            let runtime = if clean.to_ascii_lowercase().contains("podman") {
                ContainerRuntime::Podman
            } else {
                ContainerRuntime::Docker
            };
            return vec![SocketCandidate {
                path: PathBuf::from(clean),
                runtime,
            }];
        }
    }

    let mut raw: Vec<SocketCandidate> = Vec::new();

    if let Ok(docker_host) = std::env::var("DOCKER_HOST") {
        if let Some(sock) = docker_host.trim().strip_prefix("unix://") {
            if !sock.is_empty() {
                let runtime = if sock.to_ascii_lowercase().contains("podman") {
                    ContainerRuntime::Podman
                } else {
                    ContainerRuntime::Docker
                };
                raw.push(SocketCandidate {
                    path: PathBuf::from(sock),
                    runtime,
                });
            }
        }
    }

    raw.push(SocketCandidate {
        path: PathBuf::from("/var/run/docker.sock"),
        runtime: ContainerRuntime::Docker,
    });
    raw.push(SocketCandidate {
        path: PathBuf::from("/run/podman/podman.sock"),
        runtime: ContainerRuntime::Podman,
    });

    if let Ok(xdg_runtime) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = xdg_runtime.trim();
        if !trimmed.is_empty() {
            raw.push(SocketCandidate {
                path: PathBuf::from(trimmed).join("podman/podman.sock"),
                runtime: ContainerRuntime::Podman,
            });
        }
    }

    if let Some(uid) = current_uid() {
        raw.push(SocketCandidate {
            path: PathBuf::from(format!("/run/user/{uid}/podman/podman.sock")),
            runtime: ContainerRuntime::Podman,
        });
    }

    dedup_candidates(raw)
}

fn dedup_candidates(candidates: Vec<SocketCandidate>) -> Vec<SocketCandidate> {
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut out = Vec::with_capacity(candidates.len());
    for cand in candidates {
        let key = std::fs::canonicalize(&cand.path).unwrap_or_else(|_| cand.path.clone());
        if seen_paths.insert(key) {
            out.push(cand);
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn current_uid() -> Option<u32> {
    // SAFETY: `geteuid()` is a thread-safe POSIX syscall with no preconditions.
    Some(unsafe { libc::geteuid() })
}

#[cfg(not(target_os = "linux"))]
fn current_uid() -> Option<u32> {
    None
}

/// Probe all local Docker and Podman Unix sockets and collect container metadata.
///
/// Degrades silently (`docker_available = false`, `podman_available = false`) when no daemon
/// socket exists or is reachable.
pub fn collect_containers(distro: &str) -> ContainerDiscovery {
    let candidates = discover_socket_candidates();
    collect_containers_from_candidates(distro, &candidates)
}

/// Probe an explicit list of Unix socket candidates (testable directly without env vars).
pub fn collect_containers_from_candidates(
    distro: &str,
    candidates: &[SocketCandidate],
) -> ContainerDiscovery {
    let mut result = ContainerDiscovery::default();
    let mut seen_ids: HashSet<String> = HashSet::new();

    for cand in candidates {
        if !cand.path.exists() {
            continue;
        }
        match list_containers_on_socket(&cand.path, cand.runtime, distro) {
            Ok(containers) => {
                match cand.runtime {
                    ContainerRuntime::Docker => result.docker_available = true,
                    ContainerRuntime::Podman => result.podman_available = true,
                }
                for c in containers {
                    if seen_ids.insert(c.id.clone()) {
                        result.containers.push(c);
                    }
                }
            }
            Err(_) => {
                // Degrade silently on ENOENT, EACCES, ECONNREFUSED, or timeout.
            }
        }
    }

    result.containers.sort_by(|a, b| {
        b.state
            .is_running()
            .cmp(&a.state.is_running())
            .then_with(|| a.name.cmp(&b.name))
    });

    result
}

/// Query `GET /containers/json?all=1` against a single Unix domain socket.
pub fn list_containers_on_socket(
    socket_path: &Path,
    runtime: ContainerRuntime,
    distro: &str,
) -> io::Result<Vec<ContainerInfo>> {
    let resp = unix_http_request(socket_path, "GET", "/containers/json?all=1", LIST_TIMEOUT)?;
    if !(200..300).contains(&resp.status_code) {
        return Err(io::Error::other(format!(
            "container engine returned HTTP {}",
            resp.status_code
        )));
    }
    let sock_str = socket_path.to_string_lossy();
    parse_containers_json(&resp.body, runtime, distro, Some(&sock_str))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Execute a lifecycle action (`start`, `stop`, `restart`, `kill`) against a container.
pub fn execute_container_action(
    runtime: ContainerRuntime,
    container_id: &str,
    action: ContainerActionKind,
    socket_override: Option<&str>,
) -> Result<String, String> {
    if !is_safe_container_id(container_id) {
        return Err(format!("invalid container ID '{container_id}'"));
    }

    let socket_path = resolve_action_socket(runtime, socket_override)
        .ok_or_else(|| format!("no reachable {runtime} Unix socket found"))?;

    let path = match action {
        ContainerActionKind::Start => format!("/containers/{container_id}/start"),
        ContainerActionKind::Stop => format!("/containers/{container_id}/stop?t=5"),
        ContainerActionKind::Restart => format!("/containers/{container_id}/restart?t=5"),
        ContainerActionKind::Kill => format!("/containers/{container_id}/kill"),
    };

    let resp = unix_http_request(&socket_path, "POST", &path, ACTION_TIMEOUT)
        .map_err(|e| format!("failed to contact {runtime} at {}: {e}", socket_path.display()))?;

    let short = &container_id[..container_id.len().min(12)];
    match resp.status_code {
        200 | 204 => Ok(format!("Container {short} {action} succeeded")),
        304 => Ok(format!("Container {short} already in requested state ({action})")),
        code => {
            let detail = extract_engine_error_message(&resp.body)
                .unwrap_or_else(|| format!("HTTP {code}"));
            Err(format!("Container {short} {action} failed: {detail}"))
        }
    }
}

fn resolve_action_socket(
    runtime: ContainerRuntime,
    socket_override: Option<&str>,
) -> Option<PathBuf> {
    if let Some(raw) = socket_override.filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(raw.trim().strip_prefix("unix://").unwrap_or(raw.trim()));
        if p.exists() {
            return Some(p);
        }
    }

    let candidates = discover_socket_candidates();
    // Prefer matching runtime first, then any existing candidate.
    if let Some(c) = candidates
        .iter()
        .find(|c| c.runtime == runtime && c.path.exists())
    {
        return Some(c.path.clone());
    }
    candidates
        .into_iter()
        .find(|c| c.path.exists())
        .map(|c| c.path)
}

fn is_safe_container_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn extract_engine_error_message(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct EngineError {
        message: Option<String>,
    }
    if let Ok(parsed) = serde_json::from_slice::<EngineError>(body) {
        if let Some(msg) = parsed.message.filter(|m| !m.trim().is_empty()) {
            return Some(msg);
        }
    }
    let text = String::from_utf8_lossy(body).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[cfg(unix)]
struct DeadlineStream<'a> {
    stream: &'a mut UnixStream,
    deadline: Instant,
}

#[cfg(unix)]
impl<'a> DeadlineStream<'a> {
    fn remaining(&self) -> io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "HTTP request total deadline exceeded",
                )
            })
    }
}

#[cfg(unix)]
impl Read for DeadlineStream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let rem = self.remaining()?;
        self.stream.set_read_timeout(Some(rem))?;
        self.stream.read(buf)
    }
}

#[cfg(unix)]
impl Write for DeadlineStream<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let rem = self.remaining()?;
        self.stream.set_write_timeout(Some(rem))?;
        self.stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let rem = self.remaining()?;
        self.stream.set_write_timeout(Some(rem))?;
        self.stream.flush()
    }
}

#[cfg(unix)]
pub fn unix_http_request(
    socket_path: &Path,
    method: &str,
    path: &str,
    timeout: Duration,
) -> io::Result<HttpResponse> {
    let mut stream = UnixStream::connect(socket_path)?;
    let mut bounded = DeadlineStream {
        stream: &mut stream,
        deadline: Instant::now() + timeout,
    };

    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nUser-Agent: dev-process-radar/0.1\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    bounded.write_all(request.as_bytes())?;
    bounded.flush()?;

    read_http_response(&mut bounded)
}

#[cfg(not(unix))]
pub fn unix_http_request(
    _socket_path: &Path,
    _method: &str,
    _path: &str,
    _timeout: Duration,
) -> io::Result<HttpResponse> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Unix domain sockets are only supported on Unix platforms",
    ))
}

/// Read and decode an HTTP/1.1 response from any stream, handling both
/// `Content-Length` and `Transfer-Encoding: chunked` (as well as `204`/`304` and EOF framing).
pub fn read_http_response<R: Read>(reader: &mut R) -> io::Result<HttpResponse> {
    read_http_response_with_limit(reader, MAX_BODY_BYTES)
}

fn read_http_response_with_limit<R: Read>(
    reader: &mut R,
    max_body_bytes: usize,
) -> io::Result<HttpResponse> {
    let mut raw_head = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];

    let header_end = loop {
        if let Some(pos) = find_header_end(&raw_head) {
            break pos;
        }
        if raw_head.len() >= MAX_HEADER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP response headers exceeded limit",
            ));
        }
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF before end of HTTP headers",
            ));
        }
        raw_head.extend_from_slice(&chunk[..n]);
    };

    let head_bytes = &raw_head[..header_end];
    let leftover = raw_head[header_end + 4..].to_vec();

    let head_str = String::from_utf8_lossy(head_bytes);
    let mut lines = head_str.split("\r\n");
    let status_line = lines.next().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "missing HTTP status line")
    })?;
    let status_code = parse_status_code(status_line)?;

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    if status_code == 204 || status_code == 304 {
        return Ok(HttpResponse {
            status_code,
            headers,
            body: Vec::new(),
        });
    }

    let mut chained = io::Cursor::new(leftover).chain(reader);

    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));

    let body = if is_chunked {
        let mut buf_reader = BufReader::new(chained);
        decode_chunked_reader_with_limit(&mut buf_reader, max_body_bytes)?
    } else if let Some(cl_val) = headers.get("content-length") {
        let len: usize = cl_val.parse().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid Content-Length header")
        })?;
        if len > max_body_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP response body exceeded limit",
            ));
        }
        let mut body = vec![0u8; len];
        chained.read_exact(&mut body)?;
        body
    } else {
        let mut body = Vec::new();
        chained
            .take((max_body_bytes as u64).saturating_add(1))
            .read_to_end(&mut body)?;
        if body.len() > max_body_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP response body exceeded limit",
            ));
        }
        body
    };

    Ok(HttpResponse {
        status_code,
        headers,
        body,
    })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_status_code(status_line: &str) -> io::Result<u16> {
    let mut parts = status_line.split_whitespace();
    let _http_ver = parts.next().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "malformed HTTP status line")
    })?;
    let code_str = parts.next().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "missing HTTP status code")
    })?;
    code_str.parse::<u16>().map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidData, "non-numeric HTTP status code")
    })
}

#[cfg(test)]
pub fn decode_chunked_reader<R: BufRead>(reader: &mut R) -> io::Result<Vec<u8>> {
    decode_chunked_reader_with_limit(reader, MAX_BODY_BYTES)
}

fn decode_chunked_reader_with_limit<R: BufRead>(
    reader: &mut R,
    max_body_bytes: usize,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut line_buf = Vec::new();

    loop {
        match read_limited_line(reader, &mut line_buf, MAX_CHUNK_LINE_BYTES)? {
            LineRead::Eof => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected EOF reading chunk size",
                ));
            }
            LineRead::TooLong => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "chunk size line exceeded limit",
                ));
            }
            LineRead::Line => {}
        }

        let line_str = std::str::from_utf8(&line_buf).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "non-UTF-8 chunk size line")
        })?;
        let trimmed = line_str.trim();
        let size_hex = trimmed.split(';').next().unwrap_or("").trim();
        let chunk_size = usize::from_str_radix(size_hex, 16).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid chunk size '{size_hex}'"),
            )
        })?;

        if chunk_size == 0 {
            // Consume bounded optional trailer headers until terminating CRLF or EOF.
            let mut trailer_count = 0usize;
            loop {
                match read_limited_line(reader, &mut line_buf, MAX_CHUNK_LINE_BYTES)? {
                    LineRead::Eof => break,
                    LineRead::TooLong => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "chunked trailer header exceeded limit",
                        ));
                    }
                    LineRead::Line => {
                        if line_buf == b"\r\n" || line_buf == b"\n" {
                            break;
                        }
                        trailer_count += 1;
                        if trailer_count > MAX_CHUNK_TRAILER_LINES {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "too many chunked trailer headers",
                            ));
                        }
                    }
                }
            }
            break;
        }

        if out.len().saturating_add(chunk_size) > max_body_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "chunked HTTP body exceeded limit",
            ));
        }

        let start = out.len();
        out.resize(start + chunk_size, 0);
        reader.read_exact(&mut out[start..])?;

        // Consume trailing CRLF (or LF) after chunk data with strict byte bound.
        match read_limited_line(reader, &mut line_buf, MAX_CHUNK_LINE_BYTES)? {
            LineRead::Line if line_buf == b"\r\n" || line_buf == b"\n" => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "malformed chunked framing: missing CRLF after chunk payload",
                ));
            }
        }
    }

    Ok(out)
}

/// Convenience helper for decoding chunked transfer bytes in memory.
#[cfg(test)]
pub fn decode_chunked_bytes(input: &[u8]) -> io::Result<Vec<u8>> {
    let mut cursor = BufReader::new(io::Cursor::new(input));
    decode_chunked_reader(&mut cursor)
}

#[derive(Debug, Deserialize)]
struct DockerContainerRaw {
    #[serde(rename = "Id", default)]
    id: String,
    #[serde(rename = "Names", default)]
    names: Option<Vec<String>>,
    #[serde(rename = "Image", default)]
    image: String,
    #[serde(rename = "State", default)]
    state: String,
    #[serde(rename = "Status", default)]
    status: String,
    #[serde(rename = "Created", default)]
    created: Option<serde_json::Value>,
    #[serde(rename = "Ports", default)]
    ports: Option<Vec<DockerPortRaw>>,
    #[serde(rename = "Labels", default)]
    labels: Option<HashMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct DockerPortRaw {
    #[serde(rename = "IP", default)]
    ip: Option<String>,
    #[serde(rename = "PrivatePort", default)]
    private_port: u16,
    #[serde(rename = "PublicPort", default)]
    public_port: Option<u16>,
    #[serde(rename = "Type", default)]
    kind: Option<String>,
}

/// Parse Docker/Podman Engine API `/containers/json` payload into [`ContainerInfo`] records.
pub fn parse_containers_json(
    body: &[u8],
    runtime: ContainerRuntime,
    distro: &str,
    socket_path: Option<&str>,
) -> Result<Vec<ContainerInfo>, serde_json::Error> {
    let raw_list: Vec<DockerContainerRaw> = serde_json::from_slice(body)?;
    let mut containers = Vec::with_capacity(raw_list.len());

    for raw in raw_list {
        let short_id: String = raw.id.chars().take(12).collect();
        let name = raw
            .names
            .as_deref()
            .and_then(|ns| ns.first())
            .map(|n| n.trim_start_matches('/').to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| short_id.clone());

        let state = ContainerState::from_engine_str(&raw.state);

        let mut ports: Vec<PortMapping> = Vec::new();
        if let Some(raw_ports) = raw.ports {
            for p in raw_ports {
                if p.private_port == 0 {
                    continue;
                }
                let protocol = match p.kind.as_deref() {
                    Some(k) if k.eq_ignore_ascii_case("udp") => Protocol::Udp,
                    _ => Protocol::Tcp,
                };
                let mapping = PortMapping {
                    host_ip: p.ip.filter(|s| !s.is_empty()),
                    host_port: p.public_port.filter(|&hp| hp > 0),
                    container_port: p.private_port,
                    protocol,
                };
                if !ports.contains(&mapping) {
                    ports.push(mapping);
                }
            }
        }
        ports.sort_by_key(|p| (p.host_port.unwrap_or(u16::MAX), p.container_port, p.protocol));

        let compose_project = raw
            .labels
            .as_ref()
            .and_then(|l| l.get("com.docker.compose.project"))
            .cloned();
        let compose_service = raw
            .labels
            .as_ref()
            .and_then(|l| l.get("com.docker.compose.service"))
            .cloned();

        let created_at_ms = raw.created.as_ref().and_then(|v| {
            v.as_i64().filter(|&ts| ts > 0).map(|ts| {
                let u = ts as u64;
                if u < 10_000_000_000_000 {
                    u.saturating_mul(1_000)
                } else {
                    u
                }
            })
        });

        containers.push(ContainerInfo {
            id: raw.id,
            short_id,
            name,
            image: raw.image,
            runtime,
            state,
            status: raw.status,
            ports,
            compose_project,
            compose_service,
            created_at_ms,
            distro: distro.to_string(),
            socket_path: socket_path.map(str::to_string),
        });
    }

    Ok(containers)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::net::UnixListener;
    #[cfg(unix)]
    use std::sync::{Arc, Mutex};
    #[cfg(unix)]
    use std::thread;

    #[test]
    fn decodes_chunked_transfer_encoding_with_extensions_and_trailers() {
        let raw = b"4;ext=val\r\nWiki\r\n5\r\npedia\r\nE\r\n in\r\n\r\nchunks.\r\n0\r\nX-Trailer: ok\r\n\r\n";
        let decoded = decode_chunked_bytes(raw).expect("decode chunked");
        assert_eq!(decoded, b"Wikipedia in\r\n\r\nchunks.");
    }

    #[test]
    fn reads_http_response_both_content_length_and_chunked() {
        let cl_resp = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n[]";
        let parsed = read_http_response(&mut io::Cursor::new(cl_resp)).expect("parse CL");
        assert_eq!(parsed.status_code, 200);
        assert_eq!(parsed.body, b"[]");

        let chunked_resp =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n7\r\n[{\"Id\":\r\n7\r\n\"abc\"}]\r\n0\r\n\r\n";
        let parsed_chunked =
            read_http_response(&mut io::Cursor::new(chunked_resp)).expect("parse chunked");
        assert_eq!(parsed_chunked.status_code, 200);
        assert_eq!(parsed_chunked.body, b"[{\"Id\":\"abc\"}]");

        let no_content = b"HTTP/1.1 204 No Content\r\nServer: Docker/27.0\r\n\r\n";
        let parsed_204 = read_http_response(&mut io::Cursor::new(no_content)).expect("parse 204");
        assert_eq!(parsed_204.status_code, 204);
        assert!(parsed_204.body.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn mock_unix_socket_docker_api_lists_containers_chunked_and_stops_container() {
        let sock_path = std::env::temp_dir().join(format!(
            "radar-mock-docker-{}-{}.sock",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_file(&sock_path);

        let listener = UnixListener::bind(&sock_path).expect("bind mock unix socket");
        let seen_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen_requests);

        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept client");
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                let mut req_line = String::new();
                reader.read_line(&mut req_line).expect("read request line");
                // Drain remaining headers.
                loop {
                    let mut h = String::new();
                    let n = reader.read_line(&mut h).expect("read header");
                    if n == 0 || h == "\r\n" || h == "\n" {
                        break;
                    }
                }
                seen_clone.lock().unwrap().push(req_line.trim().to_string());

                if req_line.starts_with("GET /containers/json?all=1") {
                    let payload = r#"[
                        {
                            "Id": "a1b2c3d4e5f6789012345678901234567890abcdef1234567890abcdef123456",
                            "Names": ["/radar-postgres"],
                            "Image": "postgres:16-alpine",
                            "State": "running",
                            "Status": "Up 2 hours",
                            "Created": 1730000000,
                            "Ports": [
                                {"IP": "127.0.0.1", "PrivatePort": 5432, "PublicPort": 5432, "Type": "tcp"}
                            ],
                            "Labels": {
                                "com.docker.compose.project": "dev-stack",
                                "com.docker.compose.service": "db"
                            }
                        },
                        {
                            "Id": "fedcba0987654321098765432109876543210987654321098765432109876543",
                            "Names": ["/old-redis"],
                            "Image": "redis:7-alpine",
                            "State": "exited",
                            "Status": "Exited (0) 5 minutes ago",
                            "Created": 1729999000,
                            "Ports": null,
                            "Labels": {}
                        }
                    ]"#;
                    // Split into two chunks to verify real Transfer-Encoding: chunked over UnixStream!
                    let split_at = payload.len() / 2;
                    let part1 = &payload.as_bytes()[..split_at];
                    let part2 = &payload.as_bytes()[split_at..];
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                        part1.len(),
                        std::str::from_utf8(part1).unwrap(),
                        part2.len(),
                        std::str::from_utf8(part2).unwrap()
                    );
                    stream.write_all(resp.as_bytes()).expect("write chunked resp");
                } else if req_line.starts_with(
                    "POST /containers/a1b2c3d4e5f6789012345678901234567890abcdef1234567890abcdef123456/stop?t=5",
                ) {
                    stream
                        .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
                        .expect("write 204");
                } else {
                    stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 21\r\n\r\n{\"message\":\"unknown\"}")
                        .expect("write 404");
                }
                let _ = stream.flush();
            }
        });

        let discovery = collect_containers_from_candidates(
            "Ubuntu-24.04",
            &[SocketCandidate {
                path: sock_path.clone(),
                runtime: ContainerRuntime::Docker,
            }],
        );
        assert!(discovery.docker_available);
        assert!(!discovery.podman_available);
        assert_eq!(discovery.containers.len(), 2);

        let pg = &discovery.containers[0];
        assert_eq!(pg.name, "radar-postgres");
        assert_eq!(pg.short_id, "a1b2c3d4e5f6");
        assert_eq!(pg.image, "postgres:16-alpine");
        assert_eq!(pg.state, ContainerState::Running);
        assert_eq!(pg.compose_project.as_deref(), Some("dev-stack"));
        assert_eq!(pg.compose_service.as_deref(), Some("db"));
        assert_eq!(pg.ports.len(), 1);
        assert_eq!(pg.ports[0].host_port, Some(5432));
        assert_eq!(pg.ports[0].container_port, 5432);
        assert_eq!(pg.distro, "Ubuntu-24.04");

        let redis = &discovery.containers[1];
        assert_eq!(redis.name, "old-redis");
        assert_eq!(redis.state, ContainerState::Exited);

        let sock_str = sock_path.to_string_lossy().into_owned();
        let stop_msg = execute_container_action(
            ContainerRuntime::Docker,
            &pg.id,
            ContainerActionKind::Stop,
            Some(&sock_str),
        )
        .expect("stop action succeeds");
        assert!(stop_msg.contains("a1b2c3d4e5f6"));

        server.join().expect("join mock server");
        let reqs = seen_requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].starts_with("GET /containers/json?all=1"));
        assert!(reqs[1].contains("/stop?t=5"));

        let _ = std::fs::remove_file(&sock_path);
    }

    #[test]
    fn degrades_silently_when_socket_missing() {
        let missing = PathBuf::from("/tmp/definitely-does-not-exist-radar-docker.sock");
        let discovery = collect_containers_from_candidates(
            "Ubuntu",
            &[SocketCandidate {
                path: missing,
                runtime: ContainerRuntime::Docker,
            }],
        );
        assert!(!discovery.docker_available);
        assert!(!discovery.podman_available);
        assert!(discovery.containers.is_empty());
    }

    #[test]
    fn rejects_oversized_chunk_lines_trailers_and_eof_body() {
        let huge_chunk_line = format!("{}\r\n", "a".repeat(MAX_CHUNK_LINE_BYTES + 32));
        let err = decode_chunked_bytes(huge_chunk_line.as_bytes()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let huge_trailer = format!(
            "2\r\nhi\r\n0\r\nX-Big: {}\r\n\r\n",
            "b".repeat(MAX_CHUNK_LINE_BYTES + 32)
        );
        let err = decode_chunked_bytes(huge_trailer.as_bytes()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let eof_resp = b"HTTP/1.1 200 OK\r\n\r\n0123456789abcdef";
        let mut cursor = io::Cursor::new(&eof_resp[..]);
        let err = read_http_response_with_limit(&mut cursor, 8).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[cfg(unix)]
    #[test]
    fn unix_http_request_enforces_total_deadline_against_drip_server() {
        use std::os::unix::net::UnixListener;

        let sock_path = std::env::temp_dir().join(format!(
            "radar-drip-test-{}-{}.sock",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).expect("bind unix socket");

        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 256];
                let _ = stream.read(&mut req);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n");
                let _ = stream.flush();
                for _ in 0..25 {
                    if stream.write_all(b"x").is_err() || stream.flush().is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        });

        let start = Instant::now();
        let res = unix_http_request(&sock_path, "GET", "/containers/json", Duration::from_millis(120));
        let elapsed = start.elapsed();

        assert!(res.is_err(), "expected deadline timeout error");
        assert!(
            elapsed < Duration::from_millis(500),
            "drip server should be cut off near 120ms, took {elapsed:?}"
        );

        let _ = server.join();
        let _ = std::fs::remove_file(&sock_path);
    }
}
