//! Linux `/proc` process, CPU/RSS delta, and listening-socket port collector.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use radar_core::dev_context::extract_dev_context;
use radar_core::filter::is_system_noise;
use radar_core::{PortBinding, ProcessInfo, ProcessOrigin, Protocol, TrustStatus};

/// Linux `PF_KTHREAD` process flag in `/proc/<pid>/stat` field 9 (`flags`).
const PF_KTHREAD: u64 = 0x0020_0000;
const MAX_CMDLINE_BYTES: usize = 64 * 1024;
const MAX_FALLBACK_CMDLINE_BYTES: usize = 512;
const MAX_TOTAL_CMDLINE_BYTES: usize = 8 * 1024 * 1024;
const MAX_PROC_STAT_BYTES: usize = 16 * 1024;

fn read_limited_bytes(path: &Path, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut buf = Vec::with_capacity(max_bytes.min(4096));
    file.take(max_bytes as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn read_limited_to_string(path: &Path, max_bytes: usize) -> std::io::Result<String> {
    let bytes = read_limited_bytes(path, max_bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Parsed numeric and name fields from `/proc/<pid>/stat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcStat {
    pub pid: u32,
    pub comm: String,
    pub state: char,
    pub ppid: u32,
    pub flags: u64,
    pub utime: u64,
    pub stime: u64,
    pub num_threads: u32,
    pub starttime: u64,
    pub vsize: u64,
    pub rss_pages: u64,
}

/// Parse a single `/proc/<pid>/stat` line.
///
/// Correctly handles process `comm` names containing spaces and nested parentheses
/// (e.g. `1234 (Web Content (1)) S ...`) by locating the first `(` and last `)`.
pub fn parse_proc_stat(content: &str) -> Option<ProcStat> {
    let trimmed = content.trim();
    let lparen = trimmed.find('(')?;
    let rparen = trimmed.rfind(')')?;
    if rparen <= lparen {
        return None;
    }

    let pid: u32 = trimmed[..lparen].trim().parse().ok()?;
    let comm = trimmed[lparen + 1..rparen].to_string();

    let fields: Vec<&str> = trimmed[rparen + 1..].split_whitespace().collect();
    if fields.len() < 22 {
        return None;
    }

    let state = fields[0].chars().next().unwrap_or('?');
    let ppid = fields[1].parse::<i64>().ok()?.max(0) as u32;
    let flags = fields[6].parse::<u64>().unwrap_or(0);
    let utime = fields[11].parse::<u64>().unwrap_or(0);
    let stime = fields[12].parse::<u64>().unwrap_or(0);
    let num_threads = fields[17].parse::<i64>().unwrap_or(1).max(0) as u32;
    let starttime = fields[19].parse::<u64>().unwrap_or(0);
    let vsize = fields[20].parse::<u64>().unwrap_or(0);
    let rss_pages = fields[21].parse::<i64>().unwrap_or(0).max(0) as u64;

    Some(ProcStat {
        pid,
        comm,
        state,
        ppid,
        flags,
        utime,
        stime,
        num_threads,
        starttime,
        vsize,
        rss_pages,
    })
}

/// Read `/proc/<pid>/stat` for a single PID (used by both the collector and PID-reuse guards).
pub fn read_proc_stat(pid: u32) -> Option<ProcStat> {
    let path = format!("/proc/{pid}/stat");
    let content = read_limited_to_string(Path::new(&path), MAX_PROC_STAT_BYTES).ok()?;
    parse_proc_stat(&content)
}

/// Parse `/proc/<pid>/statm` (`size resident shared ...`) returning `(resident_pages, shared_pages)`.
pub fn parse_proc_statm(content: &str) -> Option<(u64, u64)> {
    let mut parts = content.split_whitespace();
    let _size = parts.next()?;
    let resident: u64 = parts.next()?.parse().ok()?;
    let shared: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    Some((resident, shared))
}

/// Parse raw bytes from `/proc/<pid>/cmdline` (NUL-separated argv) into a readable command line.
pub fn parse_cmdline_bytes(bytes: &[u8]) -> Option<String> {
    // Trim trailing NULs.
    let end = bytes.iter().rposition(|&b| b != 0).map(|i| i + 1)?;
    let trimmed = &bytes[..end];
    if trimmed.is_empty() {
        return None;
    }

    let raw_args: Vec<String> = trimmed
        .split(|&b| b == 0)
        .filter(|seg| !seg.is_empty())
        .map(|seg| String::from_utf8_lossy(seg).into_owned())
        .collect();

    if raw_args.is_empty() {
        return None;
    }

    if raw_args.len() == 1 {
        let single = raw_args[0].trim();
        return if single.is_empty() {
            None
        } else {
            Some(single.to_string())
        };
    }

    let mut out = String::new();
    for (idx, arg) in raw_args.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        if arg.chars().any(char::is_whitespace) {
            out.push('"');
            out.push_str(&arg.replace('"', "\\\""));
            out.push('"');
        } else {
            out.push_str(arg);
        }
    }

    Some(out)
}

/// Decode a `/proc/net/tcp` or `/proc/net/udp` IPv4 `XXXXXXXX:PPPP` local address field.
pub fn parse_proc_net_ipv4(hex_addr_port: &str) -> Option<(String, u16)> {
    let (hex_ip, hex_port) = hex_addr_port.split_once(':')?;
    if hex_ip.len() != 8 || hex_port.is_empty() || hex_port.len() > 4 {
        return None;
    }
    let ip_u32 = u32::from_str_radix(hex_ip, 16).ok()?;
    let addr = Ipv4Addr::from(ip_u32.to_le_bytes());
    let port = u16::from_str_radix(hex_port, 16).ok()?;
    Some((addr.to_string(), port))
}

/// Decode a `/proc/net/tcp6` or `/proc/net/udp6` IPv6 `32HEX:PPPP` local address field.
///
/// Linux formats `in6_addr.s6_addr32[0..4]` as four 32-bit host-order hex words.
pub fn parse_proc_net_ipv6(hex_addr_port: &str) -> Option<(String, u16)> {
    let (hex_ip, hex_port) = hex_addr_port.split_once(':')?;
    if hex_ip.len() != 32 || hex_port.is_empty() || hex_port.len() > 4 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for i in 0..4 {
        let word = u32::from_str_radix(&hex_ip[i * 8..(i + 1) * 8], 16).ok()?;
        bytes[i * 4..(i + 1) * 4].copy_from_slice(&word.to_le_bytes());
    }
    let addr = Ipv6Addr::from(bytes);
    let port = u16::from_str_radix(hex_port, 16).ok()?;
    Some((addr.to_string(), port))
}

/// Parse a `/proc/net/{tcp,tcp6,udp,udp6}` table into a map of `socket_inode -> Vec<PortBinding>`.
///
/// - For TCP: keeps state `0A` (`TCP_LISTEN`).
/// - For UDP: keeps state `07` (bound unconnected UDP sockets) with non-zero port.
pub fn parse_proc_net_table(
    content: &str,
    protocol: Protocol,
    is_ipv6: bool,
) -> HashMap<u64, Vec<PortBinding>> {
    let mut map: HashMap<u64, Vec<PortBinding>> = HashMap::new();

    for line in content.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 10 {
            continue;
        }

        let state = cols[3];
        let keep = match protocol {
            Protocol::Tcp => state.eq_ignore_ascii_case("0A"),
            Protocol::Udp => state.eq_ignore_ascii_case("07"),
        };
        if !keep {
            continue;
        }

        let Ok(inode) = cols[9].parse::<u64>() else {
            continue;
        };
        if inode == 0 {
            continue;
        }

        let parsed = if is_ipv6 {
            parse_proc_net_ipv6(cols[1])
        } else {
            parse_proc_net_ipv4(cols[1])
        };

        let Some((local_addr, port)) = parsed else {
            continue;
        };
        if port == 0 {
            continue;
        }

        let binding = PortBinding {
            protocol,
            local_addr,
            port,
            is_ipv6,
        };
        let entry = map.entry(inode).or_default();
        if !entry.contains(&binding) {
            entry.push(binding);
        }
    }

    map
}

/// Extract a socket inode from a `/proc/<pid>/fd/*` symlink target (`"socket:[12345]"`).
pub fn parse_socket_inode(link_target: &str) -> Option<u64> {
    link_target
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// Parse `/proc/stat` for the `btime <unix_secs>` boot timestamp.
pub fn parse_boot_time_secs(proc_stat: &str) -> Option<u64> {
    for line in proc_stat.lines() {
        if let Some(rest) = line.strip_prefix("btime ") {
            return rest.trim().parse().ok();
        }
    }
    None
}

/// Parse `/etc/passwd` into a `uid -> username` lookup table.
pub fn parse_passwd(content: &str) -> HashMap<u32, String> {
    let mut users = HashMap::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split(':');
        let Some(name) = parts.next() else {
            continue;
        };
        let _pw = parts.next();
        let Some(uid_str) = parts.next() else {
            continue;
        };
        if let Ok(uid) = uid_str.parse::<u32>() {
            users.entry(uid).or_insert_with(|| name.to_string());
        }
    }
    users
}

/// Parse `Uid:` line from `/proc/<pid>/status` returning the real/effective UID.
pub fn parse_status_uid(content: &str) -> Option<u32> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let mut parts = rest.split_whitespace();
            let real = parts.next().and_then(|s| s.parse::<u32>().ok());
            let eff = parts.next().and_then(|s| s.parse::<u32>().ok());
            return eff.or(real);
        }
    }
    None
}

/// Returns true if a `/proc/<pid>/stat` entry is a Linux kernel thread that should be filtered out.
pub fn is_kernel_thread(stat: &ProcStat, has_cmdline: bool) -> bool {
    stat.pid == 2 || stat.ppid == 2 || (!has_cmdline && (stat.flags & PF_KTHREAD) != 0)
}

/// Stateful Linux `/proc` collector that tracks per-process CPU ticks across snapshots.
pub struct ProcCollector {
    distro: String,
    clk_tck: u64,
    page_size: u64,
    num_cpus: u32,
    boot_time_secs: Option<u64>,
    uid_map: HashMap<u32, String>,
    prev_cpu_ticks: HashMap<(u32, u64), u64>,
    prev_sample_at: Option<Instant>,
}

impl ProcCollector {
    pub fn new(distro: impl Into<String>) -> Self {
        let clk_tck = query_clk_tck();
        let page_size = query_page_size();
        let num_cpus = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1)
            .max(1);
        let boot_time_secs = fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| parse_boot_time_secs(&s));
        let uid_map = fs::read_to_string("/etc/passwd")
            .map(|s| parse_passwd(&s))
            .unwrap_or_default();

        Self {
            distro: distro.into(),
            clk_tck,
            page_size,
            num_cpus,
            boot_time_secs,
            uid_map,
            prev_cpu_ticks: HashMap::new(),
            prev_sample_at: None,
        }
    }

    pub fn distro(&self) -> &str {
        &self.distro
    }

    pub fn hostname() -> Option<String> {
        fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn kernel_version() -> Option<String> {
        fs::read_to_string("/proc/sys/kernel/osrelease")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn now_unix_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    /// Collect all user-space processes and attach their listening TCP/UDP ports.
    pub fn collect_processes(&mut self) -> Vec<ProcessInfo> {
        let now = Instant::now();
        let elapsed_secs = self
            .prev_sample_at
            .map(|prev| now.duration_since(prev).as_secs_f64())
            .unwrap_or(0.0);

        let inode_ports = collect_listening_socket_inodes();
        let scan_fds = !inode_ports.is_empty();

        let mut next_cpu_ticks: HashMap<(u32, u64), u64> = HashMap::new();
        let mut processes = Vec::new();

        let Ok(entries) = fs::read_dir("/proc") else {
            return processes;
        };

        let origin = ProcessOrigin::Wsl(self.distro.clone());
        let mut total_cmdline_bytes = 0usize;

        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(pid_str) = file_name.to_str() else {
                continue;
            };
            if pid_str.parse::<u32>().is_err() {
                continue;
            }

            let proc_dir = entry.path();
            let Ok(stat_raw) = read_limited_to_string(&proc_dir.join("stat"), MAX_PROC_STAT_BYTES)
            else {
                continue;
            };
            let Some(stat) = parse_proc_stat(&stat_raw) else {
                continue;
            };

            let cmdline_cap = if total_cmdline_bytes < MAX_TOTAL_CMDLINE_BYTES {
                MAX_CMDLINE_BYTES
            } else {
                MAX_FALLBACK_CMDLINE_BYTES
            };
            let cmdline = read_limited_bytes(&proc_dir.join("cmdline"), cmdline_cap)
                .ok()
                .and_then(|bytes| {
                    total_cmdline_bytes = total_cmdline_bytes.saturating_add(bytes.len());
                    parse_cmdline_bytes(&bytes)
                });

            if is_kernel_thread(&stat, cmdline.is_some()) {
                continue;
            }

            let exe_path = read_clean_symlink(&proc_dir.join("exe"));
            let cwd = read_clean_symlink(&proc_dir.join("cwd"));

            let name = choose_process_name(&stat.comm, exe_path.as_deref());

            let (memory_bytes, private_bytes) =
                match read_limited_to_string(&proc_dir.join("statm"), MAX_PROC_STAT_BYTES)
                    .ok()
                    .and_then(|s| parse_proc_statm(&s))
                {
                    Some((resident_pages, shared_pages)) => (
                        resident_pages.saturating_mul(self.page_size),
                        Some(
                            resident_pages
                                .saturating_sub(shared_pages)
                                .saturating_mul(self.page_size),
                        ),
                    ),
                    None => (stat.rss_pages.saturating_mul(self.page_size), None),
                };

            let total_ticks = stat.utime.saturating_add(stat.stime);
            let key = (stat.pid, stat.starttime);
            let cpu_percent = if elapsed_secs > 0.001 {
                if let Some(&prev_ticks) = self.prev_cpu_ticks.get(&key) {
                    let delta_ticks = total_ticks.saturating_sub(prev_ticks);
                    let cpu_secs = delta_ticks as f64 / self.clk_tck.max(1) as f64;
                    let pct = (cpu_secs / (elapsed_secs * self.num_cpus as f64)) * 100.0;
                    pct.clamp(0.0, 100.0) as f32
                } else {
                    0.0
                }
            } else {
                0.0
            };
            next_cpu_ticks.insert(key, total_ticks);

            let created_at_ms = self.boot_time_secs.map(|btime| {
                let offset_ms =
                    (stat.starttime as u128 * 1_000 / self.clk_tck.max(1) as u128) as u64;
                btime.saturating_mul(1_000).saturating_add(offset_ms)
            });

            let user = resolve_proc_user(&proc_dir, &self.uid_map);

            let mut ports = if scan_fds {
                collect_pid_ports(&proc_dir, &inode_ports)
            } else {
                Vec::new()
            };
            ports.sort_by(|a, b| {
                (a.port, a.protocol, &a.local_addr).cmp(&(b.port, b.protocol, &b.local_addr))
            });
            ports.dedup();

            let dev = extract_dev_context(
                &name,
                exe_path.as_deref(),
                cmdline.as_deref(),
                cwd.as_deref(),
            );

            let mut info = ProcessInfo {
                pid: stat.pid,
                ppid: stat.ppid,
                origin: origin.clone(),
                name,
                exe_path,
                cmdline,
                cwd,
                cpu_percent,
                memory_bytes,
                private_bytes,
                thread_count: stat.num_threads,
                handle_count: None,
                session_id: None,
                start_time_ticks: stat.starttime,
                created_at_ms,
                user,
                trust: TrustStatus::Unknown,
                signer: None,
                description: None,
                is_wow64: false,
                access_denied: false,
                is_system: false,
                ports,
                dev,
            };

            info.is_system = is_system_noise(&info) || is_wsl_agent_or_plumbing(&info);
            processes.push(info);
        }

        self.prev_cpu_ticks = next_cpu_ticks;
        self.prev_sample_at = Some(now);
        processes.sort_by_key(|p| p.pid);
        processes
    }
}

fn read_clean_symlink(path: &Path) -> Option<String> {
    let target = fs::read_link(path).ok()?;
    let text = target.to_string_lossy();
    let cleaned = text.strip_suffix(" (deleted)").unwrap_or(&text);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    }
}

/// Prefer full executable basename when `/proc/<pid>/comm` is truncated or when `exe` is a real binary,
/// falling back to `comm` for multicall binaries (`busybox`, `coreutils`) or inaccessible `exe`.
fn choose_process_name(comm: &str, exe_path: Option<&str>) -> String {
    if let Some(exe) = exe_path {
        if let Some(base) = exe.rsplit('/').next().filter(|s| !s.is_empty()) {
            let lower_base = base.to_ascii_lowercase();
            if !matches!(lower_base.as_str(), "busybox" | "coreutils" | "env") {
                return base.to_string();
            }
        }
    }
    comm.to_string()
}

fn is_wsl_agent_or_plumbing(proc: &ProcessInfo) -> bool {
    let lower = proc.name.to_ascii_lowercase();
    if lower == "radar-wsl-agent"
        || lower.starts_with("dev-process-radar-agent")
        || lower == "dev-process-rad"
        || lower == "relay"
    {
        return true;
    }
    if let Some(exe) = &proc.exe_path {
        if exe == "/init" || exe.ends_with("/radar-wsl-agent") {
            return true;
        }
    }
    false
}

#[cfg(unix)]
fn resolve_proc_user(proc_dir: &Path, uid_map: &HashMap<u32, String>) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let uid = fs::metadata(proc_dir)
        .ok()
        .map(|m| m.uid())
        .or_else(|| {
            fs::read_to_string(proc_dir.join("status"))
                .ok()
                .and_then(|s| parse_status_uid(&s))
        })?;
    Some(
        uid_map
            .get(&uid)
            .cloned()
            .unwrap_or_else(|| uid.to_string()),
    )
}

#[cfg(not(unix))]
fn resolve_proc_user(proc_dir: &Path, uid_map: &HashMap<u32, String>) -> Option<String> {
    let uid = fs::read_to_string(proc_dir.join("status"))
        .ok()
        .and_then(|s| parse_status_uid(&s))?;
    Some(
        uid_map
            .get(&uid)
            .cloned()
            .unwrap_or_else(|| uid.to_string()),
    )
}

fn collect_listening_socket_inodes() -> HashMap<u64, Vec<PortBinding>> {
    let mut combined: HashMap<u64, Vec<PortBinding>> = HashMap::new();
    let tables = [
        ("/proc/net/tcp", Protocol::Tcp, false),
        ("/proc/net/tcp6", Protocol::Tcp, true),
        ("/proc/net/udp", Protocol::Udp, false),
        ("/proc/net/udp6", Protocol::Udp, true),
    ];

    for (path, protocol, is_ipv6) in tables {
        let Ok(content) = fs::read_to_string(path) else {
            continue;
        };
        let table = parse_proc_net_table(&content, protocol, is_ipv6);
        for (inode, bindings) in table {
            let entry = combined.entry(inode).or_default();
            for b in bindings {
                if !entry.contains(&b) {
                    entry.push(b);
                }
            }
        }
    }

    combined
}

fn collect_pid_ports(
    proc_dir: &Path,
    inode_ports: &HashMap<u64, Vec<PortBinding>>,
) -> Vec<PortBinding> {
    let Ok(fds) = fs::read_dir(proc_dir.join("fd")) else {
        return Vec::new();
    };
    let mut ports = Vec::new();
    for fd in fds.flatten() {
        let Ok(target) = fs::read_link(fd.path()) else {
            continue;
        };
        let Some(target_str) = target.to_str() else {
            continue;
        };
        if let Some(inode) = parse_socket_inode(target_str) {
            if let Some(bindings) = inode_ports.get(&inode) {
                ports.extend(bindings.iter().cloned());
            }
        }
    }
    ports
}

#[cfg(target_os = "linux")]
fn query_clk_tck() -> u64 {
    // SAFETY: `sysconf(_SC_CLK_TCK)` is a thread-safe POSIX query returning ticks/sec or -1.
    let val = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if val > 0 {
        val as u64
    } else {
        100
    }
}

#[cfg(not(target_os = "linux"))]
fn query_clk_tck() -> u64 {
    100
}

#[cfg(target_os = "linux")]
fn query_page_size() -> u64 {
    // SAFETY: `sysconf(_SC_PAGESIZE)` is a thread-safe POSIX query returning page size or -1.
    let val = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if val > 0 {
        val as u64
    } else {
        4096
    }
}

#[cfg(not(target_os = "linux"))]
fn query_page_size() -> u64 {
    4096
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn parses_proc_stat_with_spaces_and_nested_parens() {
        let line = "4242 (Web Content (Main)) S 1000 4242 1000 0 -1 4194304 1200 0 5 0 150 45 0 0 20 0 8 0 987654 104857600 4096 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 1 0 0 0 0 0";
        let parsed = parse_proc_stat(line).expect("parse stat");
        assert_eq!(parsed.pid, 4242);
        assert_eq!(parsed.comm, "Web Content (Main)");
        assert_eq!(parsed.state, 'S');
        assert_eq!(parsed.ppid, 1000);
        assert_eq!(parsed.flags, 4_194_304);
        assert_eq!(parsed.utime, 150);
        assert_eq!(parsed.stime, 45);
        assert_eq!(parsed.num_threads, 8);
        assert_eq!(parsed.starttime, 987_654);
        assert_eq!(parsed.vsize, 104_857_600);
        assert_eq!(parsed.rss_pages, 4096);
        assert!(!is_kernel_thread(&parsed, true));
    }

    #[test]
    fn detects_kernel_threads() {
        let kworker = "17 (kworker/u16:2) I 2 0 0 0 -1 69238880 0 0 0 0 0 12 0 0 20 0 1 0 50 0 0 18446744073709551615";
        let parsed = parse_proc_stat(kworker).expect("parse kworker");
        assert_eq!(parsed.ppid, 2);
        assert!(is_kernel_thread(&parsed, false));

        // Direct PF_KTHREAD check even if ppid wasn't 2
        let kthread_flag = "2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 0 0 0 20 0 1 0 1 0 0 0";
        let parsed2 = parse_proc_stat(kthread_flag).expect("parse kthreadd");
        assert!(is_kernel_thread(&parsed2, false));
    }

    #[test]
    fn parses_proc_net_tcp_tcp6_udp_udp6_tables() {
        let tcp_table = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 123456 1 0000000000000000 100 0 0 10 0
   1: 00000000:1538 00000000:0000 0A 00000000:00000000 00:00000000 00000000   101        0 654321 1 0000000000000000 100 0 0 10 0
   2: 0100007F:9A10 0100007F:0BB8 01 00000000:00000000 00:00000000 00000000  1000        0 999999 1 0000000000000000 20 4 30 10 -1
";
        let tcp = parse_proc_net_table(tcp_table, Protocol::Tcp, false);
        assert_eq!(tcp.len(), 2); // excludes ESTABLISHED (01)
        assert_eq!(
            tcp.get(&123456),
            Some(&vec![PortBinding::tcp("127.0.0.1", 3000)])
        );
        assert_eq!(
            tcp.get(&654321),
            Some(&vec![PortBinding::tcp("0.0.0.0", 5432)])
        );

        let tcp6_table = "\
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:1435 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 777001 1 0000000000000000 100 0 0 10 0
   1: 00000000000000000000000000000000:1F40 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00:00000000  1000        0 777002 1 0000000000000000 100 0 0 10 0
   2: 0000000000000000FFFF00000100007F:0050 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00:00000000     0        0 777003 1 0000000000000000 100 0 0 10 0
";
        let tcp6 = parse_proc_net_table(tcp6_table, Protocol::Tcp, true);
        assert_eq!(tcp6.len(), 3);
        assert_eq!(tcp6.get(&777001), Some(&vec![PortBinding::tcp("::1", 5173)]));
        assert_eq!(tcp6.get(&777002), Some(&vec![PortBinding::tcp("::", 8000)]));
        assert_eq!(
            tcp6.get(&777003),
            Some(&vec![PortBinding::tcp("::ffff:127.0.0.1", 80)])
        );

        let udp_table = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops
   0: 0100007F:0035 00000000:0000 07 00000000:00000000 00:00000000 00000000   102        0 333001 2 0000000000000000 0
   1: 00000000:0000 00000000:0000 07 00000000:00000000 00:00000000 00000000  1000        0 333002 2 0000000000000000 0
";
        let udp = parse_proc_net_table(udp_table, Protocol::Udp, false);
        assert_eq!(udp.len(), 1); // skips port 0
        assert_eq!(
            udp.get(&333001),
            Some(&vec![PortBinding::udp("127.0.0.1", 53)])
        );

        let udp6_table = "\
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops
   0: 00000000000000000000000000000000:14E9 00000000000000000000000000000000:0000 07 00000000:00000000 00:00000000 00:00000000   105        0 444001 2 0000000000000000 0
";
        let udp6 = parse_proc_net_table(udp6_table, Protocol::Udp, true);
        assert_eq!(udp6.len(), 1);
        assert_eq!(udp6.get(&444001), Some(&vec![PortBinding::udp("::", 5353)]));
    }

    #[test]
    fn parses_cmdline_and_socket_inodes() {
        let bytes = b"node\x00next\x00dev\x00--port\x003000\x00";
        assert_eq!(
            parse_cmdline_bytes(bytes).as_deref(),
            Some("node next dev --port 3000")
        );
        let spaced = b"python3\0my script.py\0--fast\0";
        assert_eq!(
            parse_cmdline_bytes(spaced).as_deref(),
            Some("python3 \"my script.py\" --fast")
        );
        assert_eq!(parse_cmdline_bytes(b"\0\0"), None);

        assert_eq!(parse_socket_inode("socket:[98765]"), Some(98765));
        assert_eq!(parse_socket_inode("pipe:[1234]"), None);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn live_proc_scan_discovers_self_and_bound_port() {
        // Bind an ephemeral TCP listener on localhost so we also verify real /proc/net/tcp + fd inode mapping.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral tcp listener");
        let bound_port = listener.local_addr().expect("local addr").port();

        let mut collector = ProcCollector::new("Ubuntu-24.04");
        let procs = collector.collect_processes();

        let self_pid = std::process::id();
        let me = procs
            .iter()
            .find(|p| p.pid == self_pid)
            .expect("live /proc scan must discover current test process");

        assert_eq!(me.origin, ProcessOrigin::Wsl("Ubuntu-24.04".into()));
        assert!(me.memory_bytes > 0, "RSS bytes must be non-zero");
        assert!(me.start_time_ticks > 0, "starttime ticks must be non-zero");
        assert!(
            me.cmdline.as_deref().is_some_and(|c| !c.is_empty()),
            "cmdline must be populated for self"
        );
        assert!(
            me.ports
                .iter()
                .any(|p| p.protocol == Protocol::Tcp && p.port == bound_port),
            "expected live listener port {bound_port} in {:?}",
            me.ports
        );
        // Ensure no kernel threads (pid == 2 or ppid == 2) slipped through.
        assert!(procs.iter().all(|p| p.pid != 2 && p.ppid != 2));

        drop(listener);
    }
}
