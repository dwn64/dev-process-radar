//! Remote PEB (`CommandLine` & `CurrentDirectory`) and image-path reader with WoW64 and
//! PPL / `ERROR_ACCESS_DENIED` graceful degradation.

#![cfg(windows)]

use std::mem::size_of;

use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessBasicInformation, ProcessWow64Information,
};
use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Threading::{
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};

use crate::handle::{
    open_process, query_is_protected_process, query_process_image_path, OwnedHandle,
};
use crate::nt_types::{
    clamp_remote_string_bytes, decode_utf16le_bytes, normalize_cwd_path, resolve_peb_string_addr,
    ProcessBasicInformation, UnicodeString32, UnicodeString64, RTL_USER_PROC_PARAMS_NORMALIZED,
};

// Offsets inside PEB / RTL_USER_PROCESS_PARAMETERS (documented in System Informer `phnt`).
const PEB64_PROCESS_PARAMETERS_OFFSET: u64 = 0x20;
const PEB32_PROCESS_PARAMETERS_OFFSET: u64 = 0x10;
const PARAMS_FLAGS_OFFSET: u64 = 0x08;

const PARAMS64_CWD_DOS_PATH_OFFSET: u64 = 0x38;
const PARAMS64_IMAGE_PATH_OFFSET: u64 = 0x60;
const PARAMS64_COMMAND_LINE_OFFSET: u64 = 0x70;

const PARAMS32_CWD_DOS_PATH_OFFSET: u64 = 0x24;
const PARAMS32_IMAGE_PATH_OFFSET: u64 = 0x38;
const PARAMS32_COMMAND_LINE_OFFSET: u64 = 0x40;

/// Static per-process inspection results extracted via `QueryFullProcessImageNameW` and remote PEB.
#[derive(Debug, Clone, Default)]
pub struct PebMetadata {
    pub exe_path: Option<String>,
    pub cmdline: Option<String>,
    pub cwd: Option<String>,
    pub is_wow64: bool,
    pub access_denied: bool,
    pub is_protected: bool,
}

/// Inspect a live Windows process's executable path, WoW64 flag, and remote PEB
/// `CommandLine` / `CurrentDirectory`.
///
/// Never fails the snapshot: on `ERROR_ACCESS_DENIED` (PPL/elevated targets), falls back to
/// `PROCESS_QUERY_LIMITED_INFORMATION` so `exe_path`, `is_wow64`, and `is_protected` are still
/// populated whenever permitted.
pub fn inspect_process_peb(pid: u32) -> PebMetadata {
    // Pseudo/kernel PIDs have no user-mode PEB.
    if pid == 0 || pid == 4 {
        return PebMetadata::default();
    }

    match open_process(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, pid) {
        Ok(handle) => {
            let mut meta = PebMetadata {
                exe_path: query_process_image_path(&handle),
                is_protected: query_is_protected_process(&handle),
                ..Default::default()
            };

            let wow64_peb = query_wow64_peb(&handle);
            if wow64_peb != 0 {
                meta.is_wow64 = true;
                read_peb32_strings(&handle, wow64_peb as u64, &mut meta);
            } else {
                read_peb64_strings(&handle, &mut meta);
            }

            meta
        }
        Err(ERROR_ACCESS_DENIED) => {
            let mut meta = PebMetadata {
                access_denied: true,
                ..Default::default()
            };
            if let Ok(limited) = open_process(PROCESS_QUERY_LIMITED_INFORMATION, pid) {
                meta.exe_path = query_process_image_path(&limited);
                meta.is_protected = query_is_protected_process(&limited);
                meta.is_wow64 = query_wow64_peb(&limited) != 0;
            }
            meta
        }
        Err(_) => {
            // Process likely exited between enumeration and inspection.
            PebMetadata::default()
        }
    }
}

fn query_wow64_peb(handle: &OwnedHandle) -> usize {
    let mut wow64_peb: usize = 0;
    let mut ret_len: u32 = 0;
    let status = unsafe {
        NtQueryInformationProcess(
            handle.as_raw(),
            ProcessWow64Information,
            (&mut wow64_peb as *mut usize).cast(),
            size_of::<usize>() as u32,
            &mut ret_len,
        )
    };
    if status >= 0 {
        wow64_peb
    } else {
        0
    }
}

fn read_peb64_strings(handle: &OwnedHandle, meta: &mut PebMetadata) {
    let mut pbi = ProcessBasicInformation::default();
    let mut ret_len: u32 = 0;
    let status = unsafe {
        NtQueryInformationProcess(
            handle.as_raw(),
            ProcessBasicInformation,
            (&mut pbi as *mut ProcessBasicInformation).cast(),
            size_of::<ProcessBasicInformation>() as u32,
            &mut ret_len,
        )
    };
    if status < 0 || pbi.peb_base_address == 0 {
        return;
    }

    let peb_addr = pbi.peb_base_address as u64;
    let Some(params_ptr_addr) = peb_addr.checked_add(PEB64_PROCESS_PARAMETERS_OFFSET) else {
        return;
    };
    let Some(params_addr) = read_remote_pod::<u64>(handle, params_ptr_addr) else {
        return;
    };
    if params_addr == 0 {
        return;
    }

    let flags = params_addr
        .checked_add(PARAMS_FLAGS_OFFSET)
        .and_then(|addr| read_remote_pod::<u32>(handle, addr))
        .unwrap_or(RTL_USER_PROC_PARAMS_NORMALIZED);

    if let Some(us) = params_addr
        .checked_add(PARAMS64_COMMAND_LINE_OFFSET)
        .and_then(|addr| read_remote_pod::<UnicodeString64>(handle, addr))
    {
        meta.cmdline = read_remote_unicode_string(handle, params_addr, us.buffer, us.length, flags);
    }

    if let Some(us) = params_addr
        .checked_add(PARAMS64_CWD_DOS_PATH_OFFSET)
        .and_then(|addr| read_remote_pod::<UnicodeString64>(handle, addr))
    {
        if let Some(raw_cwd) =
            read_remote_unicode_string(handle, params_addr, us.buffer, us.length, flags)
        {
            meta.cwd = normalize_cwd_path(raw_cwd);
        }
    }

    if meta.exe_path.is_none() {
        if let Some(us) = params_addr
            .checked_add(PARAMS64_IMAGE_PATH_OFFSET)
            .and_then(|addr| read_remote_pod::<UnicodeString64>(handle, addr))
        {
            meta.exe_path =
                read_remote_unicode_string(handle, params_addr, us.buffer, us.length, flags);
        }
    }
}

fn read_peb32_strings(handle: &OwnedHandle, wow64_peb: u64, meta: &mut PebMetadata) {
    let Some(params_ptr_addr) = wow64_peb.checked_add(PEB32_PROCESS_PARAMETERS_OFFSET) else {
        return;
    };
    let Some(params32) = read_remote_pod::<u32>(handle, params_ptr_addr) else {
        return;
    };
    if params32 == 0 {
        return;
    }
    let params_addr = params32 as u64;

    let flags = params_addr
        .checked_add(PARAMS_FLAGS_OFFSET)
        .and_then(|addr| read_remote_pod::<u32>(handle, addr))
        .unwrap_or(RTL_USER_PROC_PARAMS_NORMALIZED);

    if let Some(us) = params_addr
        .checked_add(PARAMS32_COMMAND_LINE_OFFSET)
        .and_then(|addr| read_remote_pod::<UnicodeString32>(handle, addr))
    {
        meta.cmdline =
            read_remote_unicode_string(handle, params_addr, us.buffer as u64, us.length, flags);
    }

    if let Some(us) = params_addr
        .checked_add(PARAMS32_CWD_DOS_PATH_OFFSET)
        .and_then(|addr| read_remote_pod::<UnicodeString32>(handle, addr))
    {
        if let Some(raw_cwd) =
            read_remote_unicode_string(handle, params_addr, us.buffer as u64, us.length, flags)
        {
            meta.cwd = normalize_cwd_path(raw_cwd);
        }
    }

    if meta.exe_path.is_none() {
        if let Some(us) = params_addr
            .checked_add(PARAMS32_IMAGE_PATH_OFFSET)
            .and_then(|addr| read_remote_pod::<UnicodeString32>(handle, addr))
        {
            meta.exe_path =
                read_remote_unicode_string(handle, params_addr, us.buffer as u64, us.length, flags);
        }
    }
}

fn read_remote_pod<T: Copy>(handle: &OwnedHandle, remote_addr: u64) -> Option<T> {
    if remote_addr == 0 {
        return None;
    }
    let mut val = std::mem::MaybeUninit::<T>::uninit();
    let mut bytes_read: usize = 0;
    let ok = unsafe {
        ReadProcessMemory(
            handle.as_raw(),
            remote_addr as usize as *const core::ffi::c_void,
            val.as_mut_ptr().cast(),
            size_of::<T>(),
            &mut bytes_read,
        )
    };
    if ok != 0 && bytes_read == size_of::<T>() {
        // SAFETY: `ReadProcessMemory` initialized all `size_of::<T>()` bytes.
        Some(unsafe { val.assume_init() })
    } else {
        None
    }
}

fn read_remote_unicode_string(
    handle: &OwnedHandle,
    params_addr: u64,
    buffer_addr: u64,
    raw_byte_len: u16,
    flags: u32,
) -> Option<String> {
    let byte_len = clamp_remote_string_bytes(raw_byte_len);
    if byte_len == 0 {
        return None;
    }
    let addr = resolve_peb_string_addr(params_addr, buffer_addr, flags)?;

    let mut buf = vec![0u8; byte_len];
    let mut bytes_read: usize = 0;
    let ok = unsafe {
        ReadProcessMemory(
            handle.as_raw(),
            addr as usize as *const core::ffi::c_void,
            buf.as_mut_ptr().cast(),
            byte_len,
            &mut bytes_read,
        )
    };
    if ok == 0 || bytes_read == 0 {
        return None;
    }

    let valid_len = bytes_read.min(buf.len());
    let decoded = decode_utf16le_bytes(&buf[..valid_len]);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}
