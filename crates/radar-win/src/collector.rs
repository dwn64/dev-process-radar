//! Native Windows process, PEB metadata, cached trust, and listening-port collector.

#![cfg(windows)]

use std::collections::HashSet;
use std::mem::size_of;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use radar_core::{
    extract_dev_context, filetime_to_unix_ms, is_system_noise, CoreError, DevContext, HostSnapshot,
    ProcessInfo, ProcessOrigin, TrustStatus,
};
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Win32::Foundation::{FILETIME, STATUS_INFO_LENGTH_MISMATCH};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows_sys::Win32::System::Threading::GetSystemTimes;

use crate::net::PortCollector;
use crate::nt_types::{
    compute_system_cpu_percent, filetime_to_u64, parse_system_process_info_buffer, CpuDeltaTracker,
    ProcessKey, ProcessMetaCache, RawProcessEntry,
};
use crate::peb::{inspect_process_peb, PebMetadata};
use crate::trust::TrustCache;

/// Initial aligned buffer capacity (512 KiB = 65,536 `u64` words) for `NtQuerySystemInformation`.
const INITIAL_PROC_BUF_U64S: usize = (512 * 1024) / size_of::<u64>();
/// Maximum retries when growing the `SystemProcessInformation` buffer on `STATUS_INFO_LENGTH_MISMATCH`.
const MAX_SYSINFO_RETRIES: usize = 8;
/// Safety upper bound (256 MiB) for the `SystemProcessInformation` buffer.
const MAX_PROC_BUF_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone)]
struct CachedProcessMeta {
    peb: PebMetadata,
    dev: DevContext,
}

/// Execute `NtQuerySystemInformation(SystemProcessInformation)` using a reusable 8-byte-aligned
/// buffer and parse all live process entries safely.
pub fn enumerate_windows_processes(buf: &mut Vec<u64>) -> Result<Vec<RawProcessEntry>, CoreError> {
    if buf.len() < INITIAL_PROC_BUF_U64S {
        buf.resize(INITIAL_PROC_BUF_U64S, 0);
    }

    for _ in 0..MAX_SYSINFO_RETRIES {
        let byte_len = buf.len() * size_of::<u64>();
        let query_len = byte_len.min(u32::MAX as usize) as u32;
        let mut ret_len: u32 = 0;

        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buf.as_mut_ptr().cast(),
                query_len,
                &mut ret_len,
            )
        };

        if status == STATUS_INFO_LENGTH_MISMATCH {
            let grown = (ret_len as usize)
                .max(byte_len.saturating_mul(2))
                .saturating_add(65_536)
                .min(MAX_PROC_BUF_BYTES);
            let words = grown.div_ceil(size_of::<u64>());
            if words <= buf.len() {
                return Err(CoreError::Io(
                    "NtQuerySystemInformation buffer reached safety ceiling".into(),
                ));
            }
            buf.resize(words, 0);
            continue;
        }

        if status < 0 {
            return Err(crate::WinError::NtStatus {
                operation: "NtQuerySystemInformation(SystemProcessInformation)",
                status: status as u32,
            }
            .into());
        }

        let valid_bytes = if ret_len > 0 {
            (ret_len as usize).min(byte_len)
        } else {
            byte_len
        };

        // SAFETY: `buf` is a contiguous `Vec<u64>` of `byte_len` initialized bytes.
        let entries = {
            let raw_bytes =
                unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, byte_len) };
            parse_system_process_info_buffer(raw_bytes, valid_bytes)
        };

        // After a transient process-count spike, shrink the oversized buffer back down.
        let capacity_bytes = buf.capacity().saturating_mul(size_of::<u64>());
        if capacity_bytes > 2 * 1024 * 1024
            && capacity_bytes > valid_bytes.saturating_mul(4)
        {
            let target_words = valid_bytes
                .saturating_mul(2)
                .max(512 * 1024)
                .div_ceil(size_of::<u64>());
            if target_words < buf.capacity() {
                buf.resize(target_words, 0);
                buf.shrink_to_fit();
            }
        }

        return Ok(entries);
    }

    Err(CoreError::Io(
        "NtQuerySystemInformation(SystemProcessInformation) exceeded resize retries".into(),
    ))
}

/// Stateful native Windows process, PEB, trust, and listening-port collector.
#[derive(Debug)]
pub struct NativeWindowsCollector {
    proc_buf: Vec<u64>,
    cpu_tracker: CpuDeltaTracker,
    meta_cache: ProcessMetaCache<CachedProcessMeta>,
    trust_cache: TrustCache,
    port_collector: PortCollector,
    last_sample_at: Option<Instant>,
    last_system_times: Option<(u64, u64, u64)>,
    cpu_count: u32,
}

impl Default for NativeWindowsCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeWindowsCollector {
    pub fn new() -> Self {
        Self {
            proc_buf: vec![0u64; INITIAL_PROC_BUF_U64S],
            cpu_tracker: CpuDeltaTracker::new(),
            meta_cache: ProcessMetaCache::new(),
            trust_cache: TrustCache::new(),
            port_collector: PortCollector::new(),
            last_sample_at: None,
            last_system_times: None,
            cpu_count: detect_logical_cpu_count(),
        }
    }

    /// Release large reusable buffers and caches while hidden in the tray.
    ///
    /// The 512 KiB–256 MiB kernel enumeration buffer, per-process metadata cache, and CPU delta
    /// tracker are all freed immediately and repopulate cleanly on the next [`Self::collect_host`].
    pub fn on_park(&mut self) {
        self.proc_buf = Vec::new();
        self.meta_cache = ProcessMetaCache::new();
        self.cpu_tracker = CpuDeltaTracker::new();
        self.last_sample_at = None;
        self.last_system_times = None;
    }

    pub fn collect_host(&mut self) -> Result<HostSnapshot, CoreError> {
        let now_instant = Instant::now();
        let elapsed_ns = self
            .last_sample_at
            .map(|prev| now_instant.saturating_duration_since(prev).as_nanos() as u64)
            .unwrap_or(0);
        self.last_sample_at = Some(now_instant);

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        let mut warnings = Vec::new();
        let raw_entries = enumerate_windows_processes(&mut self.proc_buf)?;
        let mut port_map = self.port_collector.collect(&mut warnings);

        let (total_memory_bytes, used_memory_bytes) = query_system_memory();
        let total_cpu_percent = self.sample_system_cpu_percent();
        let cpu_count = self.cpu_count;

        let mut active_keys = HashSet::with_capacity(raw_entries.len());
        let mut processes = Vec::with_capacity(raw_entries.len());

        for raw in raw_entries {
            let key = ProcessKey::new(raw.pid, raw.create_time_100ns);
            active_keys.insert(key);

            let cpu_percent =
                self.cpu_tracker
                    .update(key, raw.cpu_time_100ns, elapsed_ns, cpu_count);

            let cached = self.meta_cache.get_or_insert_with(key, || {
                let peb = inspect_process_peb(raw.pid);
                let dev = extract_dev_context(
                    &raw.name,
                    peb.exe_path.as_deref(),
                    peb.cmdline.as_deref(),
                    peb.cwd.as_deref(),
                );
                CachedProcessMeta { peb, dev }
            });

            let trust_info = cached
                .peb
                .exe_path
                .as_deref()
                .map(|p| self.trust_cache.lookup(p))
                .unwrap_or_default();

            let trust = if cached.peb.is_protected
                || (cached.peb.access_denied
                    && cached.peb.exe_path.is_none()
                    && trust_info.trust == TrustStatus::Unknown)
            {
                TrustStatus::Protected
            } else {
                trust_info.trust
            };

            let ports = port_map.remove(&raw.pid).unwrap_or_default();
            let created_at_ms = filetime_to_unix_ms(raw.create_time_100ns);

            let mut info = ProcessInfo {
                pid: raw.pid,
                ppid: raw.ppid,
                origin: ProcessOrigin::Windows,
                name: raw.name,
                exe_path: cached.peb.exe_path.clone(),
                cmdline: cached.peb.cmdline.clone(),
                cwd: cached.peb.cwd.clone(),
                cpu_percent,
                memory_bytes: raw.working_set_bytes,
                private_bytes: Some(raw.private_bytes),
                thread_count: raw.thread_count,
                handle_count: Some(raw.handle_count),
                session_id: Some(raw.session_id),
                start_time_ticks: raw.create_time_100ns,
                created_at_ms,
                user: None,
                trust,
                signer: trust_info.signer,
                description: trust_info.description,
                is_wow64: cached.peb.is_wow64,
                access_denied: cached.peb.access_denied,
                is_system: false,
                ports,
                dev: cached.dev.clone(),
            };

            info.is_system = is_system_noise(&info);
            processes.push(info);
        }

        self.cpu_tracker.retain_active(&active_keys);
        self.meta_cache.retain_active(&active_keys);

        Ok(HostSnapshot {
            timestamp_ms,
            processes,
            total_memory_bytes,
            used_memory_bytes,
            cpu_count,
            total_cpu_percent,
            warnings,
        })
    }

    fn sample_system_cpu_percent(&mut self) -> f32 {
        let mut idle = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut kernel = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut user = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        if ok == 0 {
            return 0.0;
        }
        let curr = (
            filetime_to_u64(idle.dwLowDateTime, idle.dwHighDateTime),
            filetime_to_u64(kernel.dwLowDateTime, kernel.dwHighDateTime),
            filetime_to_u64(user.dwLowDateTime, user.dwHighDateTime),
        );
        let pct = self
            .last_system_times
            .map(|prev| compute_system_cpu_percent(prev, curr))
            .unwrap_or(0.0);
        self.last_system_times = Some(curr);
        pct
    }
}

fn detect_logical_cpu_count() -> u32 {
    let std_count = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1);
    let mut si: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    unsafe { GetSystemInfo(&mut si) };
    std_count.max(si.dwNumberOfProcessors).max(1)
}

fn query_system_memory() -> (u64, u64) {
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        let total = mem.ullTotalPhys;
        let used = total.saturating_sub(mem.ullAvailPhys);
        (total, used)
    } else {
        (0, 0)
    }
}
