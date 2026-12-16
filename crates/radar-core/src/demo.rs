//! Rich, realistic interactive demo provider (`--demo` mode) so Dev Process Radar can be
//! tested, previewed, and screenshotted identically on Linux and Windows without root or Win32 APIs.

use std::collections::HashSet;

use crate::dev_context::extract_dev_context;
use crate::model::{
    HostSnapshot, PortBinding, ProcessIdentity, ProcessInfo, ProcessOrigin, Protocol,
    SystemSnapshot, TrustStatus, WslHostStatus,
};
use crate::traits::{
    ActionExecutor, ActionOutcome, ActionRequest, CoreError, KillMode, KillScope,
    ProcessCollector, WslManager,
};
use crate::tree::ProcessTree;
use crate::wsl::{
    ContainerActionKind, ContainerInfo, ContainerRuntime, ContainerState, PortMapping,
    WslDistroSnapshot,
};

const BASE_EPOCH_MS: u64 = 1_765_880_000_000;
const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;

/// Stateful, interactive demo backend implementing [`ProcessCollector`], [`WslManager`],
/// and [`ActionExecutor`].
#[derive(Debug, Clone)]
pub struct DemoDataProvider {
    tick: u64,
    host_processes: Vec<ProcessInfo>,
    wsl_distros: Vec<WslDistroSnapshot>,
    total_memory_bytes: u64,
    cpu_count: u32,
}

impl Default for DemoDataProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl DemoDataProvider {
    /// Construct a fresh demo environment populated with ~20 realistic Windows dev processes,
    /// ~9 Windows system-noise processes, listening dev ports, a running WSL `Ubuntu-24.04`
    /// distro with Linux dev processes, and Docker + Podman containers.
    pub fn new() -> Self {
        let mut provider = Self {
            tick: 0,
            host_processes: Vec::new(),
            wsl_distros: Vec::new(),
            total_memory_bytes: 32 * GB,
            cpu_count: 16,
        };
        provider.reset();
        provider
    }

    /// Restore all demo processes and containers to their initial state.
    pub fn reset(&mut self) {
        self.tick = 0;
        self.host_processes = build_initial_windows_processes();
        self.wsl_distros = vec![build_initial_wsl_ubuntu()];
    }

    /// Advance the demo clock by one tick and return a unified [`SystemSnapshot`].
    pub fn collect_system_snapshot(&mut self) -> SystemSnapshot {
        let host = self
            .collect_host()
            .expect("demo host collection is infallible");
        let (wsl_status, wsl_distros) = self.poll(&host.processes);
        SystemSnapshot::from_parts(host, wsl_status, wsl_distros, true)
    }

    /// Execute any UI [`ActionRequest`] directly against the demo state.
    pub fn execute_action(&mut self, request: &ActionRequest) -> Result<ActionOutcome, CoreError> {
        match request {
            ActionRequest::KillProcess {
                target,
                mode,
                scope,
            } => match &target.origin {
                ProcessOrigin::Windows => {
                    let snapshot = self.host_processes.clone();
                    self.kill_host_process(target, &snapshot, *mode, *scope)
                }
                ProcessOrigin::Wsl(distro) => self.kill_wsl_process(
                    distro,
                    target.pid,
                    target.start_time_ticks,
                    *mode,
                    *scope,
                ),
            },
            ActionRequest::ContainerAction {
                distro,
                runtime,
                container_id,
                action,
            } => self.container_action(distro, *runtime, container_id, *action),
            ActionRequest::OpenFolder { path, origin } => self.open_folder(path, origin),
            ActionRequest::CopyText { text } => Ok(ActionOutcome::success(
                format!("Copied {} chars to clipboard (demo)", text.len()),
                vec![],
            )),
            ActionRequest::RefreshNow => Ok(ActionOutcome::success("Refreshed demo snapshot", vec![])),
        }
    }

    fn current_timestamp_ms(&self) -> u64 {
        BASE_EPOCH_MS + self.tick * 1_500
    }

    fn jittered_processes(source: &[ProcessInfo], tick: u64) -> Vec<ProcessInfo> {
        source
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut cloned = p.clone();
                // Deterministic gentle CPU/memory oscillation so UI sparklines feel alive.
                let phase = ((tick as usize).wrapping_add(i * 7)) % 12;
                let factor = match phase {
                    0..=3 => 1.0 + (phase as f32) * 0.06,
                    4..=7 => 1.18 - ((phase - 4) as f32) * 0.07,
                    _ => 0.90 + ((phase - 8) as f32) * 0.03,
                };
                if cloned.cpu_percent > 0.05 {
                    cloned.cpu_percent = ((cloned.cpu_percent * factor) * 10.0).round() / 10.0;
                }
                let mem_delta = (phase as i64 - 6) * 512 * 1024;
                if mem_delta >= 0 {
                    cloned.memory_bytes = cloned.memory_bytes.saturating_add(mem_delta as u64);
                } else {
                    cloned.memory_bytes =
                        cloned.memory_bytes.saturating_sub(mem_delta.unsigned_abs());
                }
                cloned
            })
            .collect()
    }
}

impl ProcessCollector for DemoDataProvider {
    fn collect_host(&mut self) -> Result<HostSnapshot, CoreError> {
        self.tick += 1;
        let processes = Self::jittered_processes(&self.host_processes, self.tick);
        let used_memory_bytes: u64 = processes
            .iter()
            .fold(6 * GB, |acc, p| acc.saturating_add(p.memory_bytes))
            .min(self.total_memory_bytes - 2 * GB);
        let total_cpu_percent: f32 = processes
            .iter()
            .map(|p| p.cpu_percent)
            .sum::<f32>()
            .min(100.0);

        Ok(HostSnapshot {
            timestamp_ms: self.current_timestamp_ms(),
            processes,
            total_memory_bytes: self.total_memory_bytes,
            used_memory_bytes,
            cpu_count: self.cpu_count,
            total_cpu_percent: (total_cpu_percent * 10.0).round() / 10.0,
            warnings: Vec::new(),
        })
    }
}

impl WslManager for DemoDataProvider {
    fn poll(&mut self, host_processes: &[ProcessInfo]) -> (WslHostStatus, Vec<WslDistroSnapshot>) {
        let vm_running = host_processes.iter().any(crate::filter::is_wsl_vm_process);
        if !vm_running {
            return (WslHostStatus::Sleeping, Vec::new());
        }

        let now = self.current_timestamp_ms();
        let distros: Vec<WslDistroSnapshot> = self
            .wsl_distros
            .iter()
            .map(|d| {
                let mut cloned = d.clone();
                cloned.collected_at_ms = now;
                cloned.processes = Self::jittered_processes(&d.processes, self.tick);
                cloned
            })
            .collect();
        let names = distros.iter().map(|d| d.distro.clone()).collect();
        (
            WslHostStatus::Active {
                running_distros: names,
            },
            distros,
        )
    }

    fn kill_wsl_process(
        &mut self,
        distro: &str,
        pid: u32,
        start_time_ticks: u64,
        mode: KillMode,
        scope: KillScope,
    ) -> Result<ActionOutcome, CoreError> {
        let Some(d) = self.wsl_distros.iter_mut().find(|d| d.distro == distro) else {
            return Err(CoreError::WslError(format!(
                "WSL distro '{distro}' is not running"
            )));
        };

        let Some(target_proc) = d.processes.iter().find(|p| p.pid == pid) else {
            return Err(CoreError::NotFound(format!(
                "WSL process PID {pid} in {distro}"
            )));
        };

        if start_time_ticks != 0
            && target_proc.start_time_ticks != 0
            && target_proc.start_time_ticks != start_time_ticks
        {
            return Err(CoreError::PidReused {
                pid,
                expected_ticks: start_time_ticks,
                actual_ticks: target_proc.start_time_ticks,
            });
        }

        let to_remove: Vec<u32> = match scope {
            KillScope::Single => vec![pid],
            KillScope::ProcessTree => {
                let tree = ProcessTree::build(&d.processes);
                tree.descendants_postorder(&ProcessOrigin::Wsl(distro.to_string()), pid)
                    .into_iter()
                    .map(|id| id.pid)
                    .collect()
            }
        };

        let remove_set: HashSet<u32> = to_remove.iter().copied().collect();
        d.processes.retain(|p| !remove_set.contains(&p.pid));

        let sig = match mode {
            KillMode::Graceful => "SIGTERM",
            KillMode::Force => "SIGKILL",
        };
        Ok(ActionOutcome::success(
            format!(
                "Sent {sig} in {distro}: terminated {} process(es)",
                to_remove.len()
            ),
            to_remove,
        ))
    }

    fn container_action(
        &mut self,
        distro: &str,
        runtime: ContainerRuntime,
        container_id: &str,
        action: ContainerActionKind,
    ) -> Result<ActionOutcome, CoreError> {
        let Some(d) = self.wsl_distros.iter_mut().find(|d| d.distro == distro) else {
            return Err(CoreError::WslError(format!(
                "WSL distro '{distro}' is not running"
            )));
        };

        let Some(container) = d
            .containers
            .iter_mut()
            .find(|c| c.runtime == runtime && (c.id == container_id || c.short_id == container_id))
        else {
            return Err(CoreError::ContainerError(format!(
                "container '{container_id}' not found in {distro}"
            )));
        };

        match action {
            ContainerActionKind::Stop => {
                container.state = ContainerState::Exited;
                container.status = "Exited (0) just now".into();
            }
            ContainerActionKind::Kill => {
                container.state = ContainerState::Exited;
                container.status = "Exited (137) just now".into();
            }
            ContainerActionKind::Start => {
                container.state = ContainerState::Running;
                container.status = "Up 1 second".into();
            }
            ContainerActionKind::Restart => {
                container.state = ContainerState::Running;
                container.status = "Up 1 second (restarted)".into();
            }
        }

        Ok(ActionOutcome::success(
            format!("{} container '{}' ({})", action, container.name, runtime),
            vec![],
        ))
    }

    fn shutdown(&mut self) {}
}

impl ActionExecutor for DemoDataProvider {
    fn kill_host_process(
        &mut self,
        target: &ProcessIdentity,
        _snapshot: &[ProcessInfo],
        mode: KillMode,
        scope: KillScope,
    ) -> Result<ActionOutcome, CoreError> {
        let Some(existing) = self.host_processes.iter().find(|p| p.pid == target.pid) else {
            return Err(CoreError::NotFound(format!("Windows PID {}", target.pid)));
        };

        if existing.trust == TrustStatus::Protected || existing.access_denied {
            return Err(CoreError::AccessDenied(format!(
                "{} (PID {}) is protected by Windows (PPL)",
                existing.name, existing.pid
            )));
        }

        if !target.matches_live(existing.pid, existing.start_time_ticks) {
            return Err(CoreError::PidReused {
                pid: target.pid,
                expected_ticks: target.start_time_ticks,
                actual_ticks: existing.start_time_ticks,
            });
        }

        let to_remove: Vec<u32> = match scope {
            KillScope::Single => vec![target.pid],
            KillScope::ProcessTree => {
                let tree = ProcessTree::build(&self.host_processes);
                tree.descendants_postorder(&ProcessOrigin::Windows, target.pid)
                    .into_iter()
                    .map(|id| id.pid)
                    .collect()
            }
        };

        let remove_set: HashSet<u32> = to_remove.iter().copied().collect();
        self.host_processes.retain(|p| !remove_set.contains(&p.pid));

        let verb = match (mode, scope) {
            (KillMode::Graceful, KillScope::Single) => "Closed",
            (KillMode::Graceful, KillScope::ProcessTree) => "Closed tree",
            (KillMode::Force, KillScope::Single) => "Terminated",
            (KillMode::Force, KillScope::ProcessTree) => "Terminated tree",
        };

        Ok(ActionOutcome::success(
            format!("{verb}: {} process(es) ended", to_remove.len()),
            to_remove,
        ))
    }

    fn open_folder(&mut self, path: &str, origin: &ProcessOrigin) -> Result<ActionOutcome, CoreError> {
        Ok(ActionOutcome::success(
            format!("Opened folder '{path}' ({origin}) [demo]"),
            vec![],
        ))
    }
}

#[allow(clippy::too_many_arguments)]
fn mk_proc(
    pid: u32,
    ppid: u32,
    origin: ProcessOrigin,
    name: &str,
    exe_path: Option<&str>,
    cmdline: Option<&str>,
    cwd: Option<&str>,
    cpu_percent: f32,
    mem_mb: u64,
    threads: u32,
    age_secs: u64,
    trust: TrustStatus,
    signer: Option<&str>,
    ports: Vec<PortBinding>,
    is_system: bool,
) -> ProcessInfo {
    let created = BASE_EPOCH_MS.saturating_sub(age_secs * 1_000);
    let dev = extract_dev_context(name, exe_path, cmdline, cwd);
    let access_denied = trust == TrustStatus::Protected;
    ProcessInfo {
        pid,
        ppid,
        origin,
        name: name.to_string(),
        exe_path: exe_path.map(str::to_string),
        cmdline: cmdline.map(str::to_string),
        cwd: cwd.map(str::to_string),
        cpu_percent,
        memory_bytes: mem_mb * MB,
        private_bytes: Some((mem_mb * 85 / 100) * MB),
        thread_count: threads,
        handle_count: Some(threads * 14 + 32),
        session_id: Some(if is_system { 0 } else { 1 }),
        start_time_ticks: created * 10_000 + u64::from(pid),
        created_at_ms: Some(created),
        user: Some(if is_system { "NT AUTHORITY\\SYSTEM" } else { "DEVBOX\\dev" }.into()),
        trust,
        signer: signer.map(str::to_string),
        description: None,
        is_wow64: false,
        access_denied,
        is_system,
        ports,
        dev,
    }
}

fn build_initial_windows_processes() -> Vec<ProcessInfo> {
    let w = ProcessOrigin::Windows;
    vec![
        // --- Developer processes (~20 realistic Windows dev processes with trees & ports) ---
        mk_proc(
            12480,
            6120,
            w.clone(),
            "node.exe",
            Some(r"C:\Program Files\nodejs\node.exe"),
            Some(r#""C:\Program Files\nodejs\node.exe" C:\Users\dev\work\admin-web\node_modules\.bin\next dev -p 3000"#),
            Some(r"C:\Users\dev\work\admin-web"),
            4.2,
            412,
            18,
            5_420,
            TrustStatus::VerifiedVendor,
            Some("OpenJS Foundation"),
            vec![PortBinding::tcp("0.0.0.0", 3000)],
            false,
        ),
        mk_proc(
            12614,
            12480,
            w.clone(),
            "node.exe",
            Some(r"C:\Program Files\nodejs\node.exe"),
            Some(r"node.exe C:\Users\dev\work\admin-web\node_modules\next\dist\compiled\jest-worker\processChild.js"),
            Some(r"C:\Users\dev\work\admin-web"),
            1.8,
            238,
            11,
            5_415,
            TrustStatus::VerifiedVendor,
            Some("OpenJS Foundation"),
            vec![],
            false,
        ),
        mk_proc(
            13100,
            6120,
            w.clone(),
            "pnpm.exe",
            Some(r"C:\Users\dev\AppData\Local\pnpm\pnpm.exe"),
            Some("pnpm.exe run dev"),
            Some(r"C:\Users\dev\work\landing-site"),
            0.3,
            54,
            6,
            3_110,
            TrustStatus::Unsigned,
            None,
            vec![],
            false,
        ),
        mk_proc(
            13188,
            13100,
            w.clone(),
            "node.exe",
            Some(r"C:\Program Files\nodejs\node.exe"),
            Some(r"node.exe C:\Users\dev\work\landing-site\node_modules\vite\bin\vite.js --port 5173 --host"),
            Some(r"C:\Users\dev\work\landing-site"),
            2.6,
            196,
            14,
            3_108,
            TrustStatus::VerifiedVendor,
            Some("OpenJS Foundation"),
            vec![
                PortBinding::tcp("127.0.0.1", 5173),
                PortBinding::tcp("::1", 5173),
            ],
            false,
        ),
        mk_proc(
            13204,
            13188,
            w.clone(),
            "esbuild.exe",
            Some(r"C:\Users\dev\work\landing-site\node_modules\@esbuild\win32-x64\esbuild.exe"),
            Some("esbuild.exe --service=0.24.0 --ping"),
            Some(r"C:\Users\dev\work\landing-site"),
            0.4,
            36,
            9,
            3_106,
            TrustStatus::Unsigned,
            None,
            vec![],
            false,
        ),
        mk_proc(
            14020,
            6120,
            w.clone(),
            "python.exe",
            Some(r"C:\Users\dev\work\billing-api\.venv\Scripts\python.exe"),
            Some("python.exe -m uvicorn app.main:app --reload --port 8000"),
            Some(r"C:\Users\dev\work\billing-api"),
            1.1,
            88,
            5,
            8_900,
            TrustStatus::VerifiedVendor,
            Some("Python Software Foundation"),
            vec![],
            false,
        ),
        mk_proc(
            14088,
            14020,
            w.clone(),
            "python.exe",
            Some(r"C:\Users\dev\work\billing-api\.venv\Scripts\python.exe"),
            Some("python.exe -m uvicorn app.main:app --port 8000 --worker"),
            Some(r"C:\Users\dev\work\billing-api"),
            3.7,
            174,
            12,
            8_895,
            TrustStatus::VerifiedVendor,
            Some("Python Software Foundation"),
            vec![PortBinding::tcp("127.0.0.1", 8000)],
            false,
        ),
        mk_proc(
            14512,
            6120,
            w.clone(),
            "python.exe",
            Some(r"C:\Users\dev\work\billing-api\.venv\Scripts\python.exe"),
            Some("python.exe -m pytest -f tests/"),
            Some(r"C:\Users\dev\work\billing-api"),
            0.8,
            112,
            4,
            1_420,
            TrustStatus::VerifiedVendor,
            Some("Python Software Foundation"),
            vec![],
            false,
        ),
        mk_proc(
            15200,
            6120,
            w.clone(),
            "cargo.exe",
            Some(r"C:\Users\dev\.cargo\bin\cargo.exe"),
            Some(r#"cargo.exe watch -x "run --bin radar-api""#),
            Some(r"C:\Users\dev\work\radar-backend"),
            0.4,
            46,
            6,
            4_320,
            TrustStatus::Unsigned,
            None,
            vec![],
            false,
        ),
        mk_proc(
            15344,
            15200,
            w.clone(),
            "radar-api.exe",
            Some(r"C:\Users\dev\work\radar-backend\target\debug\radar-api.exe"),
            Some(r"C:\Users\dev\work\radar-backend\target\debug\radar-api.exe --bind 0.0.0.0:8080"),
            Some(r"C:\Users\dev\work\radar-backend"),
            1.4,
            62,
            16,
            2_110,
            TrustStatus::Unsigned,
            None,
            vec![PortBinding::tcp("0.0.0.0", 8080)],
            false,
        ),
        mk_proc(
            15610,
            9800,
            w.clone(),
            "rust-analyzer.exe",
            Some(r"C:\Users\dev\.vscode\extensions\rust-lang.rust-analyzer\server\rust-analyzer.exe"),
            Some("rust-analyzer.exe"),
            Some(r"C:\Users\dev\work\radar-backend"),
            6.5,
            1_180,
            22,
            12_600,
            TrustStatus::Unsigned,
            None,
            vec![],
            false,
        ),
        mk_proc(
            16120,
            6120,
            w.clone(),
            "air.exe",
            Some(r"C:\Users\dev\go\bin\air.exe"),
            Some("air.exe -c .air.toml"),
            Some(r"C:\Users\dev\work\edge-gateway"),
            0.5,
            28,
            8,
            6_400,
            TrustStatus::Unsigned,
            None,
            vec![],
            false,
        ),
        mk_proc(
            16195,
            16120,
            w.clone(),
            "gateway.exe",
            Some(r"C:\Users\dev\go\bin\gateway.exe"),
            Some(r"C:\Users\dev\go\bin\gateway.exe --port 8081"),
            Some(r"C:\Users\dev\work\edge-gateway"),
            1.2,
            44,
            10,
            6_395,
            TrustStatus::Unsigned,
            None,
            vec![PortBinding::tcp("127.0.0.1", 8081)],
            false,
        ),
        mk_proc(
            16700,
            6120,
            w.clone(),
            "bun.exe",
            Some(r"C:\Users\dev\.bun\bin\bun.exe"),
            Some("bun.exe run --hot src/worker.ts"),
            Some(r"C:\Users\dev\work\edge-worker"),
            1.9,
            128,
            12,
            2_750,
            TrustStatus::VerifiedVendor,
            Some("Oven Sh Inc."),
            vec![PortBinding::tcp("127.0.0.1", 4000)],
            false,
        ),
        mk_proc(
            17100,
            720,
            w.clone(),
            "postgres.exe",
            Some(r"C:\Program Files\PostgreSQL\16\bin\postgres.exe"),
            Some(r#""C:\Program Files\PostgreSQL\16\bin\postgres.exe" -D C:\pgdata"#),
            Some(r"C:\pgdata"),
            0.9,
            164,
            9,
            28_400,
            TrustStatus::VerifiedVendor,
            Some("PostgreSQL Global Development Group"),
            vec![
                PortBinding::tcp("127.0.0.1", 5432),
                PortBinding::tcp("::1", 5432),
            ],
            false,
        ),
        mk_proc(
            17142,
            17100,
            w.clone(),
            "postgres.exe",
            Some(r"C:\Program Files\PostgreSQL\16\bin\postgres.exe"),
            Some("postgres: background writer"),
            Some(r"C:\pgdata"),
            0.2,
            42,
            3,
            28_398,
            TrustStatus::VerifiedVendor,
            Some("PostgreSQL Global Development Group"),
            vec![],
            false,
        ),
        mk_proc(
            17400,
            6120,
            w.clone(),
            "redis-server.exe",
            Some(r"C:\tools\redis\redis-server.exe"),
            Some("redis-server.exe --port 6379"),
            Some(r"C:\tools\redis"),
            0.4,
            38,
            5,
            28_100,
            TrustStatus::Unsigned,
            None,
            vec![PortBinding::tcp("127.0.0.1", 6379)],
            false,
        ),
        mk_proc(
            18200,
            9800,
            w.clone(),
            "java.exe",
            Some(r"C:\Program Files\Eclipse Adoptium\jdk-21\bin\java.exe"),
            Some("java.exe -Xmx2g org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.10"),
            Some(r"C:\Users\dev\work\mobile-companion"),
            2.1,
            842,
            34,
            10_200,
            TrustStatus::VerifiedVendor,
            Some("Eclipse Foundation"),
            vec![],
            false,
        ),
        mk_proc(
            18840,
            6120,
            w.clone(),
            "ruby.exe",
            Some(r"C:\Ruby33-x64\bin\ruby.exe"),
            Some("ruby.exe bin/rails server -p 3001"),
            Some(r"C:\Users\dev\work\legacy-crm"),
            0.7,
            154,
            8,
            4_100,
            TrustStatus::Unsigned,
            None,
            vec![PortBinding::tcp("127.0.0.1", 3001)],
            false,
        ),
        mk_proc(
            19100,
            6120,
            w.clone(),
            "ngrok.exe",
            Some(r"C:\tools\ngrok\ngrok.exe"),
            Some("ngrok.exe http 3000"),
            Some(r"C:\Users\dev\work\admin-web"),
            0.3,
            32,
            7,
            1_850,
            TrustStatus::VerifiedVendor,
            Some("ngrok Inc."),
            vec![PortBinding::tcp("127.0.0.1", 4040)],
            false,
        ),
        mk_proc(
            9800,
            2100,
            w.clone(),
            "Code.exe",
            Some(r"C:\Users\dev\AppData\Local\Programs\Microsoft VS Code\Code.exe"),
            Some(r#""C:\Users\dev\AppData\Local\Programs\Microsoft VS Code\Code.exe" C:\Users\dev\work\admin-web"#),
            Some(r"C:\Users\dev\work\admin-web"),
            3.1,
            640,
            42,
            22_000,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Corporation"),
            vec![],
            false,
        ),
        mk_proc(
            6120,
            2100,
            w.clone(),
            "WindowsTerminal.exe",
            Some(r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.21\WindowsTerminal.exe"),
            Some("WindowsTerminal.exe"),
            Some(r"C:\Users\dev\work"),
            0.6,
            118,
            14,
            25_000,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Corporation"),
            vec![],
            false,
        ),
        mk_proc(
            7410,
            720,
            w.clone(),
            "com.docker.backend.exe",
            Some(r"C:\Program Files\Docker\Docker\resources\com.docker.backend.exe"),
            Some("com.docker.backend.exe -with-frontend"),
            Some(r"C:\Program Files\Docker\Docker"),
            1.3,
            210,
            26,
            36_000,
            TrustStatus::VerifiedVendor,
            Some("Docker Inc."),
            vec![],
            false,
        ),
        mk_proc(
            8192,
            4,
            w.clone(),
            "vmmemWSL",
            None,
            None,
            None,
            2.8,
            2_140,
            12,
            35_500,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Corporation"),
            vec![],
            false,
        ),
        // --- Windows System Noise (hidden by default until `Show System` is toggled) ---
        mk_proc(
            4,
            0,
            w.clone(),
            "System",
            None,
            None,
            None,
            0.4,
            14,
            190,
            86_400,
            TrustStatus::Protected,
            Some("Microsoft Windows"),
            vec![],
            true,
        ),
        mk_proc(
            720,
            580,
            w.clone(),
            "services.exe",
            Some(r"C:\Windows\System32\services.exe"),
            None,
            None,
            0.1,
            18,
            12,
            86_380,
            TrustStatus::Protected,
            Some("Microsoft Windows"),
            vec![],
            true,
        ),
        mk_proc(
            1120,
            720,
            w.clone(),
            "svchost.exe",
            Some(r"C:\Windows\System32\svchost.exe"),
            Some(r"C:\Windows\System32\svchost.exe -k netsvcs -p"),
            Some(r"C:\Windows\System32"),
            0.3,
            64,
            28,
            86_350,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Windows"),
            vec![],
            true,
        ),
        mk_proc(
            1388,
            720,
            w.clone(),
            "svchost.exe",
            Some(r"C:\Windows\System32\svchost.exe"),
            Some(r"C:\Windows\System32\svchost.exe -k LocalServiceNetworkRestricted -p"),
            Some(r"C:\Windows\System32"),
            0.2,
            42,
            16,
            86_340,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Windows"),
            vec![PortBinding::udp("0.0.0.0", 5353)],
            true,
        ),
        mk_proc(
            1620,
            660,
            w.clone(),
            "dwm.exe",
            Some(r"C:\Windows\System32\dwm.exe"),
            Some("dwm.exe"),
            Some(r"C:\Windows\System32"),
            1.4,
            148,
            19,
            86_200,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Windows"),
            vec![],
            true,
        ),
        mk_proc(
            2100,
            1940,
            w.clone(),
            "explorer.exe",
            Some(r"C:\Windows\explorer.exe"),
            Some(r"C:\Windows\explorer.exe"),
            Some(r"C:\Windows"),
            0.5,
            132,
            58,
            85_900,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Windows"),
            vec![],
            true,
        ),
        mk_proc(
            3240,
            1120,
            w.clone(),
            "RuntimeBroker.exe",
            Some(r"C:\Windows\System32\RuntimeBroker.exe"),
            Some(r"C:\Windows\System32\RuntimeBroker.exe -Embedding"),
            Some(r"C:\Windows\System32"),
            0.0,
            24,
            6,
            82_000,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Windows"),
            vec![],
            true,
        ),
        mk_proc(
            3980,
            1120,
            w.clone(),
            "SearchHost.exe",
            Some(r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe"),
            Some("SearchHost.exe -ServerName:CortanaUI.AppX"),
            Some(r"C:\Windows\System32"),
            0.1,
            94,
            22,
            80_000,
            TrustStatus::MicrosoftSigned,
            Some("Microsoft Windows"),
            vec![],
            true,
        ),
        mk_proc(
            4112,
            720,
            w,
            "MsMpEng.exe",
            Some(r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18\MsMpEng.exe"),
            None,
            None,
            0.9,
            268,
            34,
            86_300,
            TrustStatus::Protected,
            Some("Microsoft Corporation"),
            vec![],
            true,
        ),
    ]
}

fn build_initial_wsl_ubuntu() -> WslDistroSnapshot {
    let distro = "Ubuntu-24.04".to_string();
    let origin = ProcessOrigin::Wsl(distro.clone());

    let processes = vec![
        mk_proc(
            1,
            0,
            origin.clone(),
            "systemd",
            Some("/lib/systemd/systemd"),
            Some("/sbin/init"),
            Some("/"),
            0.0,
            14,
            1,
            35_400,
            TrustStatus::Unknown,
            None,
            vec![],
            true,
        ),
        mk_proc(
            1842,
            1,
            origin.clone(),
            "node",
            Some("/home/dev/.nvm/versions/node/v22.11.0/bin/node"),
            Some("node ./node_modules/.bin/tsx watch src/ws-server.ts"),
            Some("/home/dev/services/realtime-ws"),
            2.4,
            168,
            11,
            7_200,
            TrustStatus::Unknown,
            None,
            vec![PortBinding::tcp("0.0.0.0", 9000)],
            false,
        ),
        mk_proc(
            2104,
            1,
            origin.clone(),
            "python3",
            Some("/home/dev/services/ml-jobs/.venv/bin/python3"),
            Some("python3 -m celery -A worker.app worker --loglevel=info"),
            Some("/home/dev/services/ml-jobs"),
            3.2,
            312,
            8,
            6_100,
            TrustStatus::Unknown,
            None,
            vec![],
            false,
        ),
        mk_proc(
            2410,
            1,
            origin.clone(),
            "redis-server",
            Some("/usr/bin/redis-server"),
            Some("redis-server 127.0.0.1:6380"),
            Some("/var/lib/redis"),
            0.3,
            26,
            5,
            18_400,
            TrustStatus::Unknown,
            None,
            vec![PortBinding::tcp("127.0.0.1", 6380)],
            false,
        ),
        mk_proc(
            2690,
            1,
            origin,
            "nginx",
            Some("/usr/sbin/nginx"),
            Some("nginx: master process /usr/sbin/nginx -g daemon off;"),
            Some("/etc/nginx"),
            0.1,
            18,
            2,
            14_200,
            TrustStatus::Unknown,
            None,
            vec![PortBinding::tcp("0.0.0.0", 8888)],
            false,
        ),
    ];

    let containers = vec![
        ContainerInfo {
            id: "a1b2c3d4e5f60000111122223333444455556666777788889999aaaabbbbcccc".into(),
            short_id: "a1b2c3d4e5f6".into(),
            name: "dev-postgres".into(),
            image: "postgres:16-alpine".into(),
            runtime: ContainerRuntime::Docker,
            state: ContainerState::Running,
            status: "Up 3 hours (healthy)".into(),
            ports: vec![PortMapping {
                host_ip: Some("127.0.0.1".into()),
                host_port: Some(5433),
                container_port: 5432,
                protocol: Protocol::Tcp,
            }],
            compose_project: Some("dev-stack".into()),
            compose_service: Some("postgres".into()),
            created_at_ms: Some(BASE_EPOCH_MS - 10_800_000),
            distro: distro.clone(),
            socket_path: Some("/var/run/docker.sock".into()),
        },
        ContainerInfo {
            id: "b2c3d4e5f6a10000111122223333444455556666777788889999aaaabbbbdddd".into(),
            short_id: "b2c3d4e5f6a1".into(),
            name: "dev-redis".into(),
            image: "redis:7-alpine".into(),
            runtime: ContainerRuntime::Docker,
            state: ContainerState::Running,
            status: "Up 3 hours".into(),
            ports: vec![PortMapping {
                host_ip: Some("127.0.0.1".into()),
                host_port: Some(6381),
                container_port: 6379,
                protocol: Protocol::Tcp,
            }],
            compose_project: Some("dev-stack".into()),
            compose_service: Some("redis".into()),
            created_at_ms: Some(BASE_EPOCH_MS - 10_800_000),
            distro: distro.clone(),
            socket_path: Some("/var/run/docker.sock".into()),
        },
        ContainerInfo {
            id: "c3d4e5f6a1b20000111122223333444455556666777788889999aaaabbbbeeee".into(),
            short_id: "c3d4e5f6a1b2".into(),
            name: "minio-s3".into(),
            image: "minio/minio:latest".into(),
            runtime: ContainerRuntime::Docker,
            state: ContainerState::Running,
            status: "Up 2 hours".into(),
            ports: vec![
                PortMapping {
                    host_ip: Some("0.0.0.0".into()),
                    host_port: Some(9001),
                    container_port: 9001,
                    protocol: Protocol::Tcp,
                },
                PortMapping {
                    host_ip: Some("0.0.0.0".into()),
                    host_port: Some(9002),
                    container_port: 9000,
                    protocol: Protocol::Tcp,
                },
            ],
            compose_project: Some("dev-stack".into()),
            compose_service: Some("minio".into()),
            created_at_ms: Some(BASE_EPOCH_MS - 7_200_000),
            distro: distro.clone(),
            socket_path: Some("/var/run/docker.sock".into()),
        },
        ContainerInfo {
            id: "d4e5f6a1b2c30000111122223333444455556666777788889999aaaabbbbffff".into(),
            short_id: "d4e5f6a1b2c3".into(),
            name: "mailpit".into(),
            image: "axllent/mailpit:latest".into(),
            runtime: ContainerRuntime::Docker,
            state: ContainerState::Running,
            status: "Up 48 minutes".into(),
            ports: vec![
                PortMapping {
                    host_ip: Some("127.0.0.1".into()),
                    host_port: Some(1025),
                    container_port: 1025,
                    protocol: Protocol::Tcp,
                },
                PortMapping {
                    host_ip: Some("127.0.0.1".into()),
                    host_port: Some(8025),
                    container_port: 8025,
                    protocol: Protocol::Tcp,
                },
            ],
            compose_project: Some("dev-stack".into()),
            compose_service: Some("mailpit".into()),
            created_at_ms: Some(BASE_EPOCH_MS - 2_880_000),
            distro: distro.clone(),
            socket_path: Some("/var/run/docker.sock".into()),
        },
        ContainerInfo {
            id: "e5f6a1b2c3d40000111122223333444455556666777788889999aaaabbbb1111".into(),
            short_id: "e5f6a1b2c3d4".into(),
            name: "local-qdrant".into(),
            image: "qdrant/qdrant:v1.12.5".into(),
            runtime: ContainerRuntime::Podman,
            state: ContainerState::Exited,
            status: "Exited (0) 25 minutes ago".into(),
            ports: vec![PortMapping {
                host_ip: Some("127.0.0.1".into()),
                host_port: Some(6333),
                container_port: 6333,
                protocol: Protocol::Tcp,
            }],
            compose_project: None,
            compose_service: None,
            created_at_ms: Some(BASE_EPOCH_MS - 5_400_000),
            distro: distro.clone(),
            socket_path: Some("/run/user/1000/podman/podman.sock".into()),
        },
    ];

    WslDistroSnapshot {
        distro,
        collected_at_ms: BASE_EPOCH_MS,
        processes,
        containers,
        docker_available: true,
        podman_available: true,
        hostname: Some("devbox-wsl".into()),
        kernel_version: Some("6.6.36.6-microsoft-standard-WSL2".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::{filter_processes, FilterOptions};

    #[test]
    fn demo_snapshot_has_expected_ports_dev_processes_system_noise_and_wsl() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();

        assert!(snap.is_demo);
        assert!(matches!(snap.wsl_status, WslHostStatus::Active { .. }));
        assert_eq!(snap.wsl_distros.len(), 1);
        assert!(snap.all_containers().len() >= 5);

        // Required demo listening ports
        for port in [3000, 5173, 8000, 5432, 6379, 8080] {
            assert!(
                !snap.find_by_port(port).is_empty(),
                "expected demo process listening on :{port}"
            );
        }

        let stats = snap.summary_stats();
        assert!(stats.visible_dev_processes >= 20);
        assert!(stats.hidden_system_processes >= 8);

        let all_procs: Vec<ProcessInfo> = snap.all_processes().into_iter().cloned().collect();
        let default_visible = filter_processes(&all_procs, &FilterOptions::default());
        let with_system = filter_processes(
            &all_procs,
            &FilterOptions {
                show_system: true,
                ..Default::default()
            },
        );
        assert!(with_system.len() > default_visible.len());
    }

    #[test]
    fn demo_interactive_tree_kill_and_container_actions_mutate_state() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();

        // Kill pnpm (13100) tree -> should also kill Vite (13188) and esbuild (13204)
        let pnpm = snap.find_process(&ProcessOrigin::Windows, 13100).unwrap();
        let outcome = demo
            .execute_action(&ActionRequest::KillProcess {
                target: pnpm.identity(),
                mode: KillMode::Force,
                scope: KillScope::ProcessTree,
            })
            .expect("kill pnpm tree");
        assert!(outcome.ok);
        assert_eq!(outcome.affected_pids.len(), 3);

        let after = demo.collect_system_snapshot();
        assert!(after.find_process(&ProcessOrigin::Windows, 13100).is_none());
        assert!(after.find_process(&ProcessOrigin::Windows, 13188).is_none());
        assert!(after.find_process(&ProcessOrigin::Windows, 13204).is_none());

        // Stop Docker container `dev-postgres`
        let stop_res = demo
            .execute_action(&ActionRequest::ContainerAction {
                distro: "Ubuntu-24.04".into(),
                runtime: ContainerRuntime::Docker,
                container_id: "a1b2c3d4e5f6".into(),
                action: ContainerActionKind::Stop,
            })
            .expect("stop container");
        assert!(stop_res.ok);

        let after_stop = demo.collect_system_snapshot();
        let pg = after_stop
            .all_containers()
            .into_iter()
            .find(|c| c.name == "dev-postgres")
            .unwrap();
        assert_eq!(pg.state, ContainerState::Exited);

        // Protected process refuses kill
        let system_proc = after_stop.find_process(&ProcessOrigin::Windows, 4).unwrap();
        let err = demo
            .execute_action(&ActionRequest::KillProcess {
                target: system_proc.identity(),
                mode: KillMode::Force,
                scope: KillScope::Single,
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::AccessDenied(_)));
    }
}
