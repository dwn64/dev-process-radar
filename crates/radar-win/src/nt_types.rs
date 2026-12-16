//! System Informer (`phnt`) Windows NT layout definitions, safe buffer parsing,
//! UTF-16LE decoding, PEB address normalization, CPU delta math, and PID-reuse caches.
//!
//! Kept platform-independent so all layout assertions and unit tests execute on Linux CI too.

use std::collections::{HashMap, HashSet};
use std::mem::{offset_of, size_of};

/// Maximum bytes read from a remote process's PEB string (`CommandLine` / `CurrentDirectory`).
pub const MAX_REMOTE_STRING_BYTES: usize = 65_536;

/// `RTL_USER_PROC_PARAMS_NORMALIZED` flag in `RTL_USER_PROCESS_PARAMETERS.Flags`.
pub const RTL_USER_PROC_PARAMS_NORMALIZED: u32 = 0x0000_0001;

/// `UNICODE_STRING` matching Windows native pointer-width layout (`16` bytes on x64).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct UnicodeString {
    pub length: u16,
    pub maximum_length: u16,
    pub buffer: *mut u16,
}

impl Default for UnicodeString {
    fn default() -> Self {
        Self {
            length: 0,
            maximum_length: 0,
            buffer: std::ptr::null_mut(),
        }
    }
}

/// 64-bit `UNICODE_STRING` with explicit padding and `u64` remote address for `ReadProcessMemory`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnicodeString64 {
    pub length: u16,
    pub maximum_length: u16,
    pub _pad: u32,
    pub buffer: u64,
}

/// 32-bit WoW64 `UNICODE_STRING32` (`8` bytes) for reading 32-bit target PEB parameters.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnicodeString32 {
    pub length: u16,
    pub maximum_length: u16,
    pub buffer: u32,
}

/// `PROCESS_BASIC_INFORMATION` matching Windows NT `phnt` layout (`0x30` = 48 bytes on x64).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessBasicInformation {
    pub exit_status: i32,
    pub peb_base_address: usize,
    pub affinity_mask: usize,
    pub base_priority: i32,
    pub unique_process_id: usize,
    pub inherited_from_unique_process_id: usize,
}

/// Unredacted System Informer (`phnt`) `SYSTEM_PROCESS_INFORMATION` layout (`0x100` bytes on x64).
///
/// `windows-sys`'s `Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION` redacts
/// `WorkingSetPrivateSize`, `CreateTime`, `UserTime`, `KernelTime`, `InheritedFromUniqueProcessId`,
/// `PrivatePageCount`, and I/O counters into opaque `Reserved*` fields; this struct exposes every
/// documented `phnt` field directly.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PhSystemProcessInformation {
    pub next_entry_offset: u32,
    pub number_of_threads: u32,
    pub working_set_private_size: i64,
    pub hard_fault_count: u32,
    pub number_of_threads_high_watermark: u32,
    pub cycle_time: u64,
    pub create_time: i64,
    pub user_time: i64,
    pub kernel_time: i64,
    pub image_name: UnicodeString,
    pub base_priority: i32,
    pub unique_process_id: usize,
    pub inherited_from_unique_process_id: usize,
    pub handle_count: u32,
    pub session_id: u32,
    pub unique_process_key: usize,
    pub peak_virtual_size: usize,
    pub virtual_size: usize,
    pub page_fault_count: u32,
    pub peak_working_set_size: usize,
    pub working_set_size: usize,
    pub quota_peak_paged_pool_usage: usize,
    pub quota_paged_pool_usage: usize,
    pub quota_peak_non_paged_pool_usage: usize,
    pub quota_non_paged_pool_usage: usize,
    pub pagefile_usage: usize,
    pub peak_pagefile_usage: usize,
    pub private_page_count: usize,
    pub read_operation_count: i64,
    pub write_operation_count: i64,
    pub other_operation_count: i64,
    pub read_transfer_count: i64,
    pub write_transfer_count: i64,
    pub other_transfer_count: i64,
}

// Compile-time layout assertions for x64 (`phnt` exact byte offsets).
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<UnicodeString>() == 16);
    assert!(size_of::<UnicodeString64>() == 16);
    assert!(size_of::<UnicodeString32>() == 8);
    assert!(size_of::<ProcessBasicInformation>() == 0x30);
    assert!(offset_of!(ProcessBasicInformation, exit_status) == 0x00);
    assert!(offset_of!(ProcessBasicInformation, peb_base_address) == 0x08);
    assert!(offset_of!(ProcessBasicInformation, affinity_mask) == 0x10);
    assert!(offset_of!(ProcessBasicInformation, base_priority) == 0x18);
    assert!(offset_of!(ProcessBasicInformation, unique_process_id) == 0x20);
    assert!(offset_of!(ProcessBasicInformation, inherited_from_unique_process_id) == 0x28);
    assert!(size_of::<PhSystemProcessInformation>() == 0x100);

    assert!(offset_of!(PhSystemProcessInformation, next_entry_offset) == 0x00);
    assert!(offset_of!(PhSystemProcessInformation, number_of_threads) == 0x04);
    assert!(offset_of!(PhSystemProcessInformation, working_set_private_size) == 0x08);
    assert!(offset_of!(PhSystemProcessInformation, hard_fault_count) == 0x10);
    assert!(offset_of!(PhSystemProcessInformation, number_of_threads_high_watermark) == 0x14);
    assert!(offset_of!(PhSystemProcessInformation, cycle_time) == 0x18);
    assert!(offset_of!(PhSystemProcessInformation, create_time) == 0x20);
    assert!(offset_of!(PhSystemProcessInformation, user_time) == 0x28);
    assert!(offset_of!(PhSystemProcessInformation, kernel_time) == 0x30);
    assert!(offset_of!(PhSystemProcessInformation, image_name) == 0x38);
    assert!(offset_of!(PhSystemProcessInformation, base_priority) == 0x48);
    assert!(offset_of!(PhSystemProcessInformation, unique_process_id) == 0x50);
    assert!(offset_of!(PhSystemProcessInformation, inherited_from_unique_process_id) == 0x58);
    assert!(offset_of!(PhSystemProcessInformation, handle_count) == 0x60);
    assert!(offset_of!(PhSystemProcessInformation, session_id) == 0x64);
    assert!(offset_of!(PhSystemProcessInformation, unique_process_key) == 0x68);
    assert!(offset_of!(PhSystemProcessInformation, peak_virtual_size) == 0x70);
    assert!(offset_of!(PhSystemProcessInformation, virtual_size) == 0x78);
    assert!(offset_of!(PhSystemProcessInformation, page_fault_count) == 0x80);
    assert!(offset_of!(PhSystemProcessInformation, peak_working_set_size) == 0x88);
    assert!(offset_of!(PhSystemProcessInformation, working_set_size) == 0x90);
    assert!(offset_of!(PhSystemProcessInformation, quota_peak_paged_pool_usage) == 0x98);
    assert!(offset_of!(PhSystemProcessInformation, quota_paged_pool_usage) == 0xA0);
    assert!(offset_of!(PhSystemProcessInformation, quota_peak_non_paged_pool_usage) == 0xA8);
    assert!(offset_of!(PhSystemProcessInformation, quota_non_paged_pool_usage) == 0xB0);
    assert!(offset_of!(PhSystemProcessInformation, pagefile_usage) == 0xB8);
    assert!(offset_of!(PhSystemProcessInformation, peak_pagefile_usage) == 0xC0);
    assert!(offset_of!(PhSystemProcessInformation, private_page_count) == 0xC8);
    assert!(offset_of!(PhSystemProcessInformation, read_operation_count) == 0xD0);
    assert!(offset_of!(PhSystemProcessInformation, write_operation_count) == 0xD8);
    assert!(offset_of!(PhSystemProcessInformation, other_operation_count) == 0xE0);
    assert!(offset_of!(PhSystemProcessInformation, read_transfer_count) == 0xE8);
    assert!(offset_of!(PhSystemProcessInformation, write_transfer_count) == 0xF0);
    assert!(offset_of!(PhSystemProcessInformation, other_transfer_count) == 0xF8);
};

/// Parsed entry extracted from an `NtQuerySystemInformation(SystemProcessInformation)` buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawProcessEntry {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub thread_count: u32,
    pub handle_count: u32,
    pub session_id: u32,
    pub working_set_bytes: u64,
    pub private_bytes: u64,
    pub create_time_100ns: u64,
    pub cpu_time_100ns: u64,
}

/// Safely parse a raw `SystemProcessInformation` buffer into [`RawProcessEntry`] records.
///
/// Enforces strict pointer/offset bounds checks and guards against infinite loops or
/// out-of-bounds `ImageName.Buffer` pointers.
pub fn parse_system_process_info_buffer(buf: &[u8], valid_len: usize) -> Vec<RawProcessEntry> {
    let limit = valid_len.min(buf.len());
    let entry_size = size_of::<PhSystemProcessInformation>();
    if limit < entry_size {
        return Vec::new();
    }

    let buf_start = buf.as_ptr() as usize;
    let mut entries = Vec::with_capacity(256);
    let mut offset: usize = 0;
    // Hard sanity cap to guarantee termination even on malformed data.
    const MAX_ENTRIES: usize = 262_144;

    for _ in 0..MAX_ENTRIES {
        let Some(end) = offset.checked_add(entry_size) else {
            break;
        };
        if end > limit {
            break;
        }

        // SAFETY: `offset + entry_size <= limit <= buf.len()`; `read_unaligned` handles any alignment.
        let raw = unsafe {
            std::ptr::read_unaligned(buf.as_ptr().add(offset) as *const PhSystemProcessInformation)
        };

        let pid = raw.unique_process_id as u32;
        let ppid = raw.inherited_from_unique_process_id as u32;

        let name = extract_image_name(pid, raw.image_name, buf, buf_start, limit);

        let create_time_100ns = if raw.create_time > 0 {
            raw.create_time as u64
        } else {
            0
        };
        let user_100ns = if raw.user_time > 0 {
            raw.user_time as u64
        } else {
            0
        };
        let kernel_100ns = if raw.kernel_time > 0 {
            raw.kernel_time as u64
        } else {
            0
        };

        let private_bytes = if raw.private_page_count > 0 {
            raw.private_page_count as u64
        } else if raw.working_set_private_size > 0 {
            raw.working_set_private_size as u64
        } else if raw.pagefile_usage > 0 {
            raw.pagefile_usage as u64
        } else {
            0
        };

        entries.push(RawProcessEntry {
            pid,
            ppid,
            name,
            thread_count: raw.number_of_threads,
            handle_count: raw.handle_count,
            session_id: raw.session_id,
            working_set_bytes: raw.working_set_size as u64,
            private_bytes,
            create_time_100ns,
            cpu_time_100ns: kernel_100ns.saturating_add(user_100ns),
        });

        if raw.next_entry_offset == 0 {
            break;
        }

        let step = raw.next_entry_offset as usize;
        // Require forward progress past the header to prevent self-loops.
        if step < entry_size {
            break;
        }
        let Some(next_offset) = offset.checked_add(step) else {
            break;
        };
        if next_offset >= limit {
            break;
        }
        offset = next_offset;
    }

    entries
}

fn extract_image_name(
    pid: u32,
    image_name: UnicodeString,
    buf: &[u8],
    buf_start: usize,
    limit: usize,
) -> String {
    let byte_len = (image_name.length as usize) & !1;
    if byte_len > 0 && !image_name.buffer.is_null() {
        let ptr_addr = image_name.buffer as usize;
        if let Some(rel) = ptr_addr.checked_sub(buf_start) {
            if let Some(str_end) = rel.checked_add(byte_len) {
                if str_end <= limit {
                    let decoded = decode_utf16le_bytes(&buf[rel..str_end]);
                    if !decoded.is_empty() {
                        return decoded;
                    }
                }
            }
        }
    }

    if pid == 0 {
        "System Idle Process".to_string()
    } else if pid == 4 {
        "System".to_string()
    } else {
        format!("pid-{pid}")
    }
}

/// Decode raw UTF-16LE bytes into a Rust `String`, truncating at the first NUL or stripping
/// trailing NUL code units cleanly. Odd trailing bytes are ignored safely.
pub fn decode_utf16le_bytes(bytes: &[u8]) -> String {
    let even_len = bytes.len() & !1;
    if even_len == 0 {
        return String::new();
    }

    let mut units = Vec::with_capacity(even_len / 2);
    for &[lo, hi] in bytes[..even_len].as_chunks::<2>().0 {
        units.push(u16::from_le_bytes([lo, hi]));
    }
    decode_utf16_slice(&units)
}

/// Decode a slice of UTF-16 code units into a Rust `String`, stripping trailing NULs.
pub fn decode_utf16_slice(units: &[u16]) -> String {
    let mut end = units.len();
    while end > 0 && units[end - 1] == 0 {
        end -= 1;
    }
    // Also stop at an interior NUL if a caller passed a full fixed buffer.
    let slice = match units[..end].iter().position(|&c| c == 0) {
        Some(pos) => &units[..pos],
        None => &units[..end],
    };
    String::from_utf16_lossy(slice)
}

/// Resolve the remote virtual address of a `UNICODE_STRING` buffer inside
/// `RTL_USER_PROCESS_PARAMETERS`, respecting `RTL_USER_PROC_PARAMS_NORMALIZED` (`0x01`).
///
/// When the normalized bit is clear (early process init), `buffer_addr` is a byte offset
/// relative to `params_addr` instead of an absolute pointer.
pub fn resolve_peb_string_addr(params_addr: u64, buffer_addr: u64, flags: u32) -> Option<u64> {
    if buffer_addr == 0 {
        return None;
    }
    if (flags & RTL_USER_PROC_PARAMS_NORMALIZED) != 0 {
        Some(buffer_addr)
    } else {
        params_addr.checked_add(buffer_addr)
    }
}

/// Clamp a remote PEB UTF-16 string byte length to [`MAX_REMOTE_STRING_BYTES`] and align to 2 bytes.
pub fn clamp_remote_string_bytes(raw_len: u16) -> usize {
    (raw_len as usize).min(MAX_REMOTE_STRING_BYTES) & !1
}

/// Normalize a Windows directory path returned from PEB `CurrentDirectory.DosPath` by trimming
/// a trailing `\` unless it is a drive root like `C:\`.
pub fn normalize_cwd_path(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Preserve drive root (`C:\`) or UNC root, strip trailing `\` on deeper directories.
    let bytes = trimmed.as_bytes();
    let is_drive_root = bytes.len() == 3 && bytes[1] == b':' && bytes[2] == b'\\';
    if !is_drive_root && trimmed.ends_with('\\') {
        let stripped = trimmed.trim_end_matches('\\');
        if stripped.len() == 2 && stripped.as_bytes().get(1) == Some(&b':') {
            return Some(format!("{stripped}\\"));
        }
        return Some(stripped.to_string());
    }
    Some(trimmed.to_string())
}

/// Combine Windows `FILETIME` `(dwLowDateTime, dwHighDateTime)` into a 64-bit 100ns tick value.
#[inline]
pub fn filetime_to_u64(low: u32, high: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}

/// Compute normalized 0.0–100.0% CPU usage across `num_cpus` logical processors from two
/// cumulative `(kernel_time + user_time)` samples in 100ns ticks over `elapsed_ns` wall time.
pub fn compute_cpu_percent(
    prev_cpu_100ns: u64,
    curr_cpu_100ns: u64,
    elapsed_ns: u64,
    num_cpus: u32,
) -> f32 {
    if elapsed_ns == 0 || curr_cpu_100ns <= prev_cpu_100ns {
        return 0.0;
    }
    let delta_100ns = curr_cpu_100ns - prev_cpu_100ns;
    let cpu_ns = (delta_100ns as f64) * 100.0;
    let denom = (elapsed_ns as f64) * (num_cpus.max(1) as f64);
    if denom <= 0.0 {
        return 0.0;
    }
    let pct = (cpu_ns / denom) * 100.0;
    if pct.is_finite() {
        pct.clamp(0.0, 100.0) as f32
    } else {
        0.0
    }
}

/// Compute system-wide 0.0–100.0% CPU utilization from two `GetSystemTimes(idle, kernel, user)`
/// samples (note: Windows `kernel` includes `idle`).
pub fn compute_system_cpu_percent(prev: (u64, u64, u64), curr: (u64, u64, u64)) -> f32 {
    let d_idle = curr.0.saturating_sub(prev.0);
    let d_kernel = curr.1.saturating_sub(prev.1);
    let d_user = curr.2.saturating_sub(prev.2);
    let total = d_kernel.saturating_add(d_user);
    if total == 0 {
        return 0.0;
    }
    let busy = total.saturating_sub(d_idle);
    let pct = (busy as f64 / total as f64) * 100.0;
    if pct.is_finite() {
        pct.clamp(0.0, 100.0) as f32
    } else {
        0.0
    }
}

/// Composite PID-reuse-safe key for per-process caches (`(pid, create_time_100ns)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProcessKey {
    pub pid: u32,
    pub create_time: u64,
}

impl ProcessKey {
    pub const fn new(pid: u32, create_time: u64) -> Self {
        Self { pid, create_time }
    }
}

/// Tracks per-process cumulative CPU ticks keyed by `(pid, create_time)` to compute normalized
/// CPU deltas across ticks and automatically reset on PID reuse or evict dead entries.
#[derive(Debug, Default)]
pub struct CpuDeltaTracker {
    prev_ticks: HashMap<ProcessKey, u64>,
}

impl CpuDeltaTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record `curr_cpu_100ns` for `key` and return normalized 0–100% CPU usage since the
    /// previous tick. Returns `0.0` on first observation or when `create_time` changed.
    pub fn update(
        &mut self,
        key: ProcessKey,
        curr_cpu_100ns: u64,
        elapsed_ns: u64,
        num_cpus: u32,
    ) -> f32 {
        let prev = self.prev_ticks.insert(key, curr_cpu_100ns);
        match prev {
            Some(prev_val) => compute_cpu_percent(prev_val, curr_cpu_100ns, elapsed_ns, num_cpus),
            None => 0.0,
        }
    }

    /// Evict entries for processes that are no longer alive in the current snapshot.
    pub fn retain_active(&mut self, active: &HashSet<ProcessKey>) {
        self.prev_ticks.retain(|k, _| active.contains(k));
    }

    pub fn len(&self) -> usize {
        self.prev_ticks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.prev_ticks.is_empty()
    }
}

/// Static per-process metadata cache keyed by `(pid, create_time)` with dead-process eviction.
#[derive(Debug)]
pub struct ProcessMetaCache<T> {
    entries: HashMap<ProcessKey, T>,
}

impl<T> Default for ProcessMetaCache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<T> ProcessMetaCache<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: ProcessKey) -> Option<&T> {
        self.entries.get(&key)
    }

    pub fn get_or_insert_with<F>(&mut self, key: ProcessKey, f: F) -> &T
    where
        F: FnOnce() -> T,
    {
        self.entries.entry(key).or_insert_with(f)
    }

    pub fn retain_active(&mut self, active: &HashSet<ProcessKey>) {
        self.entries.retain(|k, _| active.contains(k));
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_utf16le(s: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(s.len() * 2);
        for unit in s.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn ph_system_process_information_matches_phnt_x64_layout() {
        assert_eq!(size_of::<PhSystemProcessInformation>(), 0x100);
        assert_eq!(size_of::<UnicodeString>(), 16);
        assert_eq!(size_of::<UnicodeString64>(), 16);
        assert_eq!(size_of::<UnicodeString32>(), 8);
        assert_eq!(size_of::<ProcessBasicInformation>(), 0x30);

        assert_eq!(offset_of!(PhSystemProcessInformation, next_entry_offset), 0x00);
        assert_eq!(offset_of!(PhSystemProcessInformation, number_of_threads), 0x04);
        assert_eq!(offset_of!(PhSystemProcessInformation, working_set_private_size), 0x08);
        assert_eq!(offset_of!(PhSystemProcessInformation, create_time), 0x20);
        assert_eq!(offset_of!(PhSystemProcessInformation, user_time), 0x28);
        assert_eq!(offset_of!(PhSystemProcessInformation, kernel_time), 0x30);
        assert_eq!(offset_of!(PhSystemProcessInformation, image_name), 0x38);
        assert_eq!(offset_of!(PhSystemProcessInformation, unique_process_id), 0x50);
        assert_eq!(
            offset_of!(PhSystemProcessInformation, inherited_from_unique_process_id),
            0x58
        );
        assert_eq!(offset_of!(PhSystemProcessInformation, handle_count), 0x60);
        assert_eq!(offset_of!(PhSystemProcessInformation, session_id), 0x64);
        assert_eq!(offset_of!(PhSystemProcessInformation, working_set_size), 0x90);
        assert_eq!(offset_of!(PhSystemProcessInformation, pagefile_usage), 0xB8);
        assert_eq!(offset_of!(PhSystemProcessInformation, private_page_count), 0xC8);
        assert_eq!(offset_of!(PhSystemProcessInformation, read_operation_count), 0xD0);
        assert_eq!(offset_of!(PhSystemProcessInformation, other_transfer_count), 0xF8);
    }

    #[test]
    fn parses_synthetic_system_process_info_buffer_safely() {
        let entry_size = size_of::<PhSystemProcessInformation>();
        let name_bytes = encode_utf16le("node.exe");
        // Layout: [entry0 (PID 0)] [entry1 (PID 4242) + name_bytes]
        let stride0 = entry_size;
        let total_len = stride0 + entry_size + name_bytes.len();
        let mut buf = vec![0u8; total_len];

        // Place UTF-16LE image name right after entry 1 inside the same buffer.
        let name_offset = stride0 + entry_size;
        buf[name_offset..name_offset + name_bytes.len()].copy_from_slice(&name_bytes);
        let name_ptr = unsafe { buf.as_mut_ptr().add(name_offset) as *mut u16 };

        let mut e0: PhSystemProcessInformation = unsafe { std::mem::zeroed() };
        e0.next_entry_offset = stride0 as u32;
        e0.number_of_threads = 16;
        e0.unique_process_id = 0;
        e0.kernel_time = 900_000_000;

        let mut e1: PhSystemProcessInformation = unsafe { std::mem::zeroed() };
        e1.next_entry_offset = 0;
        e1.number_of_threads = 11;
        e1.working_set_private_size = 40_000_000;
        e1.create_time = 133_500_000_000_000_000;
        e1.user_time = 3_000_000;
        e1.kernel_time = 1_000_000;
        e1.image_name = UnicodeString {
            length: name_bytes.len() as u16,
            maximum_length: name_bytes.len() as u16,
            buffer: name_ptr,
        };
        e1.unique_process_id = 4242;
        e1.inherited_from_unique_process_id = 1000;
        e1.handle_count = 312;
        e1.session_id = 1;
        e1.working_set_size = 96_000_000;
        e1.private_page_count = 64_000_000;

        unsafe {
            std::ptr::write_unaligned(buf.as_mut_ptr() as *mut PhSystemProcessInformation, e0);
            std::ptr::write_unaligned(
                buf.as_mut_ptr().add(stride0) as *mut PhSystemProcessInformation,
                e1,
            );
        }

        let parsed = parse_system_process_info_buffer(&buf, buf.len());
        assert_eq!(parsed.len(), 2);

        assert_eq!(parsed[0].pid, 0);
        assert_eq!(parsed[0].name, "System Idle Process");
        assert_eq!(parsed[0].thread_count, 16);

        assert_eq!(parsed[1].pid, 4242);
        assert_eq!(parsed[1].ppid, 1000);
        assert_eq!(parsed[1].name, "node.exe");
        assert_eq!(parsed[1].thread_count, 11);
        assert_eq!(parsed[1].handle_count, 312);
        assert_eq!(parsed[1].session_id, 1);
        assert_eq!(parsed[1].working_set_bytes, 96_000_000);
        assert_eq!(parsed[1].private_bytes, 64_000_000);
        assert_eq!(parsed[1].create_time_100ns, 133_500_000_000_000_000);
        assert_eq!(parsed[1].cpu_time_100ns, 4_000_000);
    }

    #[test]
    fn guards_against_corrupt_offsets_and_oob_image_name_pointers() {
        let entry_size = size_of::<PhSystemProcessInformation>();
        let mut buf = vec![0u8; entry_size];

        let mut bad: PhSystemProcessInformation = unsafe { std::mem::zeroed() };
        // Corrupt next_entry_offset smaller than struct size must stop loop immediately.
        bad.next_entry_offset = 16;
        bad.unique_process_id = 77;
        // Out-of-bounds image_name buffer pointer must be ignored safely without dereferencing.
        bad.image_name = UnicodeString {
            length: 16,
            maximum_length: 16,
            buffer: 0x1000 as *mut u16,
        };
        bad.working_set_private_size = 12_345;

        unsafe {
            std::ptr::write_unaligned(buf.as_mut_ptr() as *mut PhSystemProcessInformation, bad);
        }

        let parsed = parse_system_process_info_buffer(&buf, buf.len());
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].pid, 77);
        assert_eq!(parsed[0].name, "pid-77");
        assert_eq!(parsed[0].private_bytes, 12_345);

        // Truncated buffer smaller than header yields empty vec.
        assert!(parse_system_process_info_buffer(&buf[..32], 32).is_empty());
    }

    #[test]
    fn decodes_utf16le_strings_and_strips_nuls() {
        let mut bytes = encode_utf16le(r#"C:\Users\dev\next dev --port 3000"#);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(
            decode_utf16le_bytes(&bytes),
            r#"C:\Users\dev\next dev --port 3000"#
        );

        // Unicode surrogate pair + odd trailing byte handled cleanly.
        let mut unicode = encode_utf16le("🚀 radar");
        unicode.push(0xFF);
        assert_eq!(decode_utf16le_bytes(&unicode), "🚀 radar");

        // Embedded NUL terminates early.
        let embedded = [b'a' as u16, b'b' as u16, 0, b'c' as u16, 0];
        assert_eq!(decode_utf16_slice(&embedded), "ab");
        assert_eq!(decode_utf16le_bytes(&[]), "");
        assert_eq!(decode_utf16le_bytes(&[0x41]), "");
    }

    #[test]
    fn resolves_peb_string_addresses_and_clamps_lengths() {
        let params = 0x0000_01A0_0000_1000u64;
        // Normalized pointer is used directly.
        assert_eq!(
            resolve_peb_string_addr(params, 0x0000_01A0_0000_1480, RTL_USER_PROC_PARAMS_NORMALIZED),
            Some(0x0000_01A0_0000_1480)
        );
        // Unnormalized pointer is a relative offset from ProcessParameters.
        assert_eq!(
            resolve_peb_string_addr(params, 0x0000_0480, 0),
            Some(params + 0x0480)
        );
        assert_eq!(
            resolve_peb_string_addr(params, 0, RTL_USER_PROC_PARAMS_NORMALIZED),
            None
        );

        assert_eq!(clamp_remote_string_bytes(100), 100);
        assert_eq!(clamp_remote_string_bytes(101), 100);
        assert_eq!(clamp_remote_string_bytes(u16::MAX), 65_534);

        assert_eq!(
            normalize_cwd_path(r"C:\Users\dev\app\".into()),
            Some(r"C:\Users\dev\app".into())
        );
        assert_eq!(normalize_cwd_path(r"C:\".into()), Some(r"C:\".into()));
        assert_eq!(normalize_cwd_path("   ".into()), None);
    }

    #[test]
    fn computes_normalized_cpu_delta_and_system_cpu() {
        // 1 full core busy for 1 second on an 8-core machine => 12.5%
        let pct = compute_cpu_percent(5_000_000, 15_000_000, 1_000_000_000, 8);
        assert!((pct - 12.5).abs() < 0.01, "expected 12.5, got {pct}");

        // All 8 cores saturated => 100.0%
        let full = compute_cpu_percent(0, 80_000_000, 1_000_000_000, 8);
        assert!((full - 100.0).abs() < 0.01);

        // Over-reported spike clamps to 100.0%
        assert_eq!(compute_cpu_percent(0, 200_000_000, 1_000_000_000, 8), 100.0);

        // Zero elapsed or counter regression => 0.0%
        assert_eq!(compute_cpu_percent(100, 200, 0, 8), 0.0);
        assert_eq!(compute_cpu_percent(500, 400, 1_000_000_000, 8), 0.0);

        // GetSystemTimes: d_idle=750, d_kernel=850 (includes idle), d_user=150 => total=1000, busy=250 => 25%
        let sys_pct = compute_system_cpu_percent((1000, 2000, 500), (1750, 2850, 650));
        assert!((sys_pct - 25.0).abs() < 0.01, "expected 25.0, got {sys_pct}");
    }

    #[test]
    fn invalidates_cpu_and_metadata_caches_on_pid_reuse_and_evicts_dead_pids() {
        let mut cpu = CpuDeltaTracker::new();
        let mut meta: ProcessMetaCache<String> = ProcessMetaCache::new();

        let old_key = ProcessKey::new(5000, 100_000);
        assert_eq!(cpu.update(old_key, 10_000_000, 1_000_000_000, 4), 0.0);
        let pct = cpu.update(old_key, 20_000_000, 1_000_000_000, 4);
        assert!((pct - 25.0).abs() < 0.01);

        let val = meta.get_or_insert_with(old_key, || "node server.js".to_string());
        assert_eq!(val, "node server.js");

        // Same PID 5000 reused with a brand-new create_time => CPU resets to 0.0, metadata misses!
        let reused_key = ProcessKey::new(5000, 200_000);
        assert_eq!(cpu.update(reused_key, 1_000_000, 1_000_000_000, 4), 0.0);
        assert!(meta.get(reused_key).is_none());
        meta.get_or_insert_with(reused_key, || "python app.py".to_string());
        assert_eq!(meta.len(), 2);

        // Evict dead keys: only `reused_key` remains active.
        let mut active = HashSet::new();
        active.insert(reused_key);
        cpu.retain_active(&active);
        meta.retain_active(&active);

        assert_eq!(cpu.len(), 1);
        assert_eq!(meta.len(), 1);
        assert!(meta.get(old_key).is_none());
        assert_eq!(meta.get(reused_key).map(String::as_str), Some("python app.py"));
    }
}
