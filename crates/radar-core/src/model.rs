//! Shared process, network port, origin, trust, and system snapshot models.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::filter::is_system_noise;
use crate::wsl::{ContainerInfo, ContainerState, WslDistroSnapshot};

/// Transport protocol for a bound socket port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Tcp,
    Udp,
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Protocol::Tcp => f.write_str("tcp"),
            Protocol::Udp => f.write_str("udp"),
        }
    }
}

/// A listening TCP or bound UDP socket owned by a process.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PortBinding {
    pub protocol: Protocol,
    /// Bound local IP address (e.g. `"127.0.0.1"`, `"0.0.0.0"`, `"::1"`, `"::"`).
    pub local_addr: String,
    pub port: u16,
    #[serde(default)]
    pub is_ipv6: bool,
}

impl PortBinding {
    pub fn tcp(local_addr: impl Into<String>, port: u16) -> Self {
        let local_addr = local_addr.into();
        let is_ipv6 = local_addr.contains(':');
        Self {
            protocol: Protocol::Tcp,
            local_addr,
            port,
            is_ipv6,
        }
    }

    pub fn udp(local_addr: impl Into<String>, port: u16) -> Self {
        let local_addr = local_addr.into();
        let is_ipv6 = local_addr.contains(':');
        Self {
            protocol: Protocol::Udp,
            local_addr,
            port,
            is_ipv6,
        }
    }

    /// True if bound to a loopback address (`127.x.x.x` or `::1`).
    pub fn is_loopback(&self) -> bool {
        self.local_addr.starts_with("127.") || self.local_addr == "::1"
    }

    /// True if bound to all interfaces (`0.0.0.0` or `::`).
    pub fn is_wildcard(&self) -> bool {
        self.local_addr == "0.0.0.0" || self.local_addr == "::" || self.local_addr == "*"
    }

    /// Compact port badge label, e.g. `":3000"`.
    pub fn display_port(&self) -> String {
        format!(":{}", self.port)
    }

    /// Full endpoint string, e.g. `"127.0.0.1:3000"` or `"[::1]:3000"`.
    pub fn display_endpoint(&self) -> String {
        if self.is_ipv6 {
            format!("[{}]:{}", self.local_addr, self.port)
        } else {
            format!("{}:{}", self.local_addr, self.port)
        }
    }
}

/// Where a process is running (Windows host or a specific WSL2 distribution).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", content = "distro", rename_all = "snake_case")]
pub enum ProcessOrigin {
    Windows,
    Wsl(String),
}

impl ProcessOrigin {
    pub fn is_windows(&self) -> bool {
        matches!(self, ProcessOrigin::Windows)
    }

    pub fn is_wsl(&self) -> bool {
        matches!(self, ProcessOrigin::Wsl(_))
    }

    pub fn distro(&self) -> Option<&str> {
        match self {
            ProcessOrigin::Windows => None,
            ProcessOrigin::Wsl(d) => Some(d.as_str()),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            ProcessOrigin::Windows => "Windows",
            ProcessOrigin::Wsl(d) => d.as_str(),
        }
    }
}

impl fmt::Display for ProcessOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProcessOrigin::Windows => f.write_str("Windows"),
            ProcessOrigin::Wsl(d) => write!(f, "WSL ({d})"),
        }
    }
}

/// Code-signing / trust classification for a process executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustStatus {
    #[default]
    Unknown,
    MicrosoftSigned,
    VerifiedVendor,
    Unsigned,
    /// Protected Process Light (PPL) or inaccessible due to OS privilege boundaries.
    Protected,
}

impl fmt::Display for TrustStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TrustStatus::Unknown => f.write_str("Unknown"),
            TrustStatus::MicrosoftSigned => f.write_str("Microsoft Signed"),
            TrustStatus::VerifiedVendor => f.write_str("Verified Vendor"),
            TrustStatus::Unsigned => f.write_str("Unsigned"),
            TrustStatus::Protected => f.write_str("Protected (PPL)"),
        }
    }
}

/// High-level developer ecosystem category for visual color-coding and filtering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevCategory {
    NodeJs,
    Python,
    Rust,
    Go,
    Java,
    Ruby,
    Php,
    DotNet,
    Database,
    Container,
    Wsl,
    WebServer,
    BuildTool,
    Editor,
    Terminal,
    System,
    #[default]
    Other,
}

impl DevCategory {
    pub fn display_name(&self) -> &'static str {
        match self {
            DevCategory::NodeJs => "Node.js",
            DevCategory::Python => "Python",
            DevCategory::Rust => "Rust",
            DevCategory::Go => "Go",
            DevCategory::Java => "Java",
            DevCategory::Ruby => "Ruby",
            DevCategory::Php => "PHP",
            DevCategory::DotNet => ".NET",
            DevCategory::Database => "Database",
            DevCategory::Container => "Container",
            DevCategory::Wsl => "WSL",
            DevCategory::WebServer => "Web",
            DevCategory::BuildTool => "Build",
            DevCategory::Editor => "Editor",
            DevCategory::Terminal => "Terminal",
            DevCategory::System => "System",
            DevCategory::Other => "Other",
        }
    }
}

/// Developer-oriented metadata extracted from a process's name, command line, and CWD.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DevContext {
    pub category: DevCategory,
    /// Short pill/badge label, e.g. `"Node"`, `"Python"`, `"Rust"`, `"Postgres"`.
    pub badge: String,
    /// Clean human title, e.g. `"Node · next dev"` or `"Python · uvicorn main:app"`.
    pub title: String,
    /// Optional secondary detail (e.g., script path, crate name, or subcommand).
    pub detail: Option<String>,
    /// Shortened working directory, e.g. `"~/work/admin-web"`.
    pub short_cwd: Option<String>,
    /// Inferred project folder name, e.g. `"admin-web"`.
    pub project_name: Option<String>,
    /// True if recognized as a developer runtime, server, database, tool, or IDE.
    pub is_dev_process: bool,
}

/// Uniquely identifies a live process instance while guarding against PID reuse.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub origin: ProcessOrigin,
    pub pid: u32,
    /// Exact OS start timestamp/ticks (Windows FILETIME 100ns or Linux `/proc/pid/stat` starttime).
    /// `0` means unknown and skips strict start-time matching.
    pub start_time_ticks: u64,
}

impl ProcessIdentity {
    pub fn new(origin: ProcessOrigin, pid: u32, start_time_ticks: u64) -> Self {
        Self {
            origin,
            pid,
            start_time_ticks,
        }
    }

    /// Returns `true` if another process identity matches this PID and (when known) exact start time.
    pub fn matches_live(&self, other_pid: u32, other_start_time_ticks: u64) -> bool {
        if self.pid != other_pid {
            return false;
        }
        if self.start_time_ticks == 0 || other_start_time_ticks == 0 {
            return true;
        }
        self.start_time_ticks == other_start_time_ticks
    }

    /// Returns `true` if `proc` matches this identity's origin, PID, and (when known) start time.
    pub fn matches_process(&self, proc: &ProcessInfo) -> bool {
        self.origin == proc.origin && self.matches_live(proc.pid, proc.start_time_ticks)
    }
}

/// Full normalized snapshot of a single Windows or WSL process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub origin: ProcessOrigin,
    /// Executable filename, e.g. `"node.exe"` or `"python3"`.
    pub name: String,
    /// Full executable path, if accessible.
    pub exe_path: Option<String>,
    /// Full command line, if accessible.
    pub cmdline: Option<String>,
    /// Current working directory, if accessible.
    pub cwd: Option<String>,
    /// CPU utilization percentage (0.0..=100.0 normalized across system or per-core).
    pub cpu_percent: f32,
    /// Working set (Windows) or resident set size / RSS (Linux) in bytes.
    pub memory_bytes: u64,
    /// Private working set / committed private bytes, if available.
    pub private_bytes: Option<u64>,
    /// Active thread count.
    pub thread_count: u32,
    /// Open OS handle count (Windows `NtQuerySystemInformation`), if available.
    #[serde(default)]
    pub handle_count: Option<u32>,
    /// Windows session ID, if available.
    #[serde(default)]
    pub session_id: Option<u32>,
    /// Exact raw OS start timestamp/ticks for PID-reuse verification (`0` if unavailable).
    pub start_time_ticks: u64,
    /// Process creation timestamp in Unix epoch milliseconds (for uptime display).
    pub created_at_ms: Option<u64>,
    /// Owner username (if resolved).
    pub user: Option<String>,
    /// Authenticode / OS trust classification.
    #[serde(default)]
    pub trust: TrustStatus,
    /// Publisher / signer name if available (e.g. `"Microsoft Corporation"`).
    pub signer: Option<String>,
    /// Version-resource file description (e.g. `GetFileVersionInfoW` `FileDescription`), if available.
    #[serde(default)]
    pub description: Option<String>,
    /// True for 32-bit WoW64 processes running on 64-bit Windows.
    #[serde(default)]
    pub is_wow64: bool,
    /// True if detailed PEB/handle inspection returned `ERROR_ACCESS_DENIED` (e.g. PPL/elevated).
    #[serde(default)]
    pub access_denied: bool,
    /// Explicit OS-collector hint that this process is background OS noise.
    #[serde(default)]
    pub is_system: bool,
    /// Listening TCP and bound UDP ports owned by this process.
    #[serde(default)]
    pub ports: Vec<PortBinding>,
    /// Extracted developer context (badge, clean title, shortened CWD).
    #[serde(default)]
    pub dev: DevContext,
}

impl ProcessInfo {
    /// Build a `ProcessIdentity` carrying PID-reuse creation ticks.
    pub fn identity(&self) -> ProcessIdentity {
        ProcessIdentity {
            origin: self.origin.clone(),
            pid: self.pid,
            start_time_ticks: self.start_time_ticks,
        }
    }

    /// True if the smart filter classifies this process as OS system noise.
    pub fn is_system_noise(&self) -> bool {
        is_system_noise(self)
    }

    /// True if this process has at least one bound/listening port.
    pub fn has_ports(&self) -> bool {
        !self.ports.is_empty()
    }

    /// Best display title (falls back to raw process name if `dev.title` is empty).
    pub fn display_title(&self) -> &str {
        if self.dev.title.is_empty() {
            &self.name
        } else {
            &self.dev.title
        }
    }

    /// Comma-separated listening port badges (e.g. `":3000, :3001"`).
    pub fn listening_ports_summary(&self) -> String {
        let mut ports: Vec<u16> = self.ports.iter().map(|p| p.port).collect();
        ports.sort_unstable();
        ports.dedup();
        ports
            .into_iter()
            .map(|p| format!(":{p}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Compute elapsed uptime in milliseconds against a snapshot timestamp.
    pub fn uptime_ms(&self, now_ms: u64) -> Option<u64> {
        self.created_at_ms.map(|c| now_ms.saturating_sub(c))
    }
}

/// Host-only snapshot returned by a [`crate::traits::ProcessCollector`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct HostSnapshot {
    pub timestamp_ms: u64,
    pub processes: Vec<ProcessInfo>,
    pub total_memory_bytes: u64,
    pub used_memory_bytes: u64,
    pub cpu_count: u32,
    pub total_cpu_percent: f32,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Lifecycle state of WSL2 integration on the Windows host.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum WslHostStatus {
    /// No `vmmemWSL`/`vmmem` detected — Radar will NOT invoke `wsl.exe` or wake stopped distros.
    #[default]
    Sleeping,
    /// WSL2 VM is active and monitored.
    Active { running_distros: Vec<String> },
    /// WSL is not installed or unavailable on this host.
    Unavailable,
    /// Non-fatal communication error with WSL host pipe.
    Error { message: String },
}

/// Aggregate KPI metrics computed from a [`SystemSnapshot`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SnapshotStats {
    pub total_processes: usize,
    pub visible_dev_processes: usize,
    pub hidden_system_processes: usize,
    pub wsl_processes: usize,
    pub listening_ports_count: usize,
    pub running_containers: usize,
    pub total_containers: usize,
    pub dev_memory_bytes: u64,
    pub dev_cpu_percent: f32,
}

/// Unified snapshot rendered by the UI on each refresh cycle.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SystemSnapshot {
    pub timestamp_ms: u64,
    pub host_processes: Vec<ProcessInfo>,
    pub wsl_status: WslHostStatus,
    pub wsl_distros: Vec<WslDistroSnapshot>,
    pub total_memory_bytes: u64,
    pub used_memory_bytes: u64,
    pub cpu_count: u32,
    pub total_cpu_percent: f32,
    #[serde(default)]
    pub is_demo: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl SystemSnapshot {
    /// Combine a host snapshot and WSL snapshots into a unified `SystemSnapshot`.
    pub fn from_parts(
        host: HostSnapshot,
        wsl_status: WslHostStatus,
        wsl_distros: Vec<WslDistroSnapshot>,
        is_demo: bool,
    ) -> Self {
        Self {
            timestamp_ms: host.timestamp_ms,
            host_processes: host.processes,
            wsl_status,
            wsl_distros,
            total_memory_bytes: host.total_memory_bytes,
            used_memory_bytes: host.used_memory_bytes,
            cpu_count: host.cpu_count,
            total_cpu_percent: host.total_cpu_percent,
            is_demo,
            warnings: host.warnings,
        }
    }

    /// Zero-allocation iterator over all processes across Windows and active WSL distros.
    pub fn iter_processes(&self) -> impl Iterator<Item = &ProcessInfo> {
        self.host_processes.iter().chain(
            self.wsl_distros
                .iter()
                .flat_map(|distro| distro.processes.iter()),
        )
    }

    /// All processes across the Windows host and all active WSL distros.
    pub fn all_processes(&self) -> Vec<&ProcessInfo> {
        self.iter_processes().collect()
    }

    /// All containers discovered across all active WSL distros.
    pub fn all_containers(&self) -> Vec<&ContainerInfo> {
        let mut out = Vec::new();
        for distro in &self.wsl_distros {
            out.extend(distro.containers.iter());
        }
        out
    }

    /// All `(process, port)` listening bindings across Windows and WSL.
    pub fn all_listening_ports(&self) -> Vec<(&ProcessInfo, &PortBinding)> {
        let mut out = Vec::new();
        for proc in self.iter_processes() {
            for port in &proc.ports {
                out.push((proc, port));
            }
        }
        out.sort_by_key(|(_, b)| (b.port, b.protocol));
        out
    }

    /// Find all processes (Windows or WSL) bound to a specific port number.
    pub fn find_by_port(&self, port: u16) -> Vec<&ProcessInfo> {
        self.iter_processes()
            .filter(|p| p.ports.iter().any(|b| b.port == port))
            .collect()
    }

    /// Look up a specific process by origin and PID.
    pub fn find_process(&self, origin: &ProcessOrigin, pid: u32) -> Option<&ProcessInfo> {
        match origin {
            ProcessOrigin::Windows => self.host_processes.iter().find(|p| p.pid == pid),
            ProcessOrigin::Wsl(distro) => self
                .wsl_distros
                .iter()
                .find(|d| d.distro == *distro)
                .and_then(|d| d.processes.iter().find(|p| p.pid == pid)),
        }
    }

    /// Look up a specific process verifying full identity (origin, PID, and `start_time_ticks`).
    pub fn find_process_identity(&self, identity: &ProcessIdentity) -> Option<&ProcessInfo> {
        self.find_process(&identity.origin, identity.pid)
            .filter(|p| identity.matches_live(p.pid, p.start_time_ticks))
    }

    /// Compute summary KPI counts for status bars and headers.
    pub fn summary_stats(&self) -> SnapshotStats {
        let mut stats = SnapshotStats::default();

        for p in self.iter_processes() {
            stats.total_processes += 1;
            if is_system_noise(p) {
                stats.hidden_system_processes += 1;
            } else {
                stats.visible_dev_processes += 1;
                stats.dev_memory_bytes = stats.dev_memory_bytes.saturating_add(p.memory_bytes);
                stats.dev_cpu_percent += p.cpu_percent;
            }
            if p.origin.is_wsl() {
                stats.wsl_processes += 1;
            }
            stats.listening_ports_count += p.ports.len();
        }

        for c in self.all_containers() {
            stats.total_containers += 1;
            if c.state == ContainerState::Running {
                stats.running_containers += 1;
            }
        }

        stats
    }
}
