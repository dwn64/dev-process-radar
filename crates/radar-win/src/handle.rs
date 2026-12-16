//! Safe RAII Windows `HANDLE` wrapper and low-privilege process query helpers.
//!
//! Ensures zero handle leaks across all collection, PEB-inspection, and termination paths.

#![cfg(windows)]

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
};

use crate::nt_types::{decode_utf16_slice, filetime_to_u64};

/// `ProcessProtectionInformation` (`61`) for `NtQueryInformationProcess` (`PS_PROTECTION` = 1 byte).
const PROCESS_PROTECTION_INFORMATION: PROCESSINFOCLASS = 61;

/// Safe RAII owner of a Win32 `HANDLE` that unconditionally calls `CloseHandle` on `Drop`.
#[derive(Debug)]
pub struct OwnedHandle(HANDLE);

// SAFETY: Windows kernel process handles are process-global tokens safe to transfer between threads.
unsafe impl Send for OwnedHandle {}

impl OwnedHandle {
    /// Wrap a raw Win32 handle if it is non-null and not `INVALID_HANDLE_VALUE`.
    pub fn from_raw(raw: HANDLE) -> Option<Self> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(raw))
        }
    }

    #[inline]
    pub fn as_raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// Open a process handle with `access` rights, returning the Win32 `GetLastError()` code on failure.
pub fn open_process(access: u32, pid: u32) -> Result<OwnedHandle, u32> {
    let raw = unsafe { OpenProcess(access, 0, pid) };
    match OwnedHandle::from_raw(raw) {
        Some(handle) => Ok(handle),
        None => Err(unsafe { GetLastError() }),
    }
}

/// Query a process's exact creation timestamp in 100ns FILETIME ticks via `GetProcessTimes`.
pub fn query_process_create_time(handle: &OwnedHandle) -> Result<u64, u32> {
    let mut create = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = FILETIME {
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

    let ok = unsafe {
        GetProcessTimes(
            handle.as_raw(),
            &mut create,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return Err(unsafe { GetLastError() });
    }
    Ok(filetime_to_u64(create.dwLowDateTime, create.dwHighDateTime))
}

/// Query a process's full Win32 executable path via `QueryFullProcessImageNameW`.
///
/// Works with only `PROCESS_QUERY_LIMITED_INFORMATION`, succeeding even on elevated/PPL targets.
pub fn query_process_image_path(handle: &OwnedHandle) -> Option<String> {
    let mut cap: usize = 512;
    const MAX_CAP: usize = 32_768;

    loop {
        let mut buf = vec![0u16; cap];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle.as_raw(), 0, buf.as_mut_ptr(), &mut len) };
        if ok != 0 && len > 0 {
            let valid_len = (len as usize).min(buf.len());
            let decoded = decode_utf16_slice(&buf[..valid_len]);
            let trimmed = decoded.trim();
            return if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }

        let err = unsafe { GetLastError() };
        if err == ERROR_INSUFFICIENT_BUFFER && cap < MAX_CAP {
            cap = (cap * 2).min(MAX_CAP);
            continue;
        }
        return None;
    }
}

/// Query whether a process is a Protected Process / Protected Process Light (PPL).
///
/// Succeeds with `PROCESS_QUERY_LIMITED_INFORMATION` on Windows 8.1+. Returns `false` if
/// unsupported or inaccessible.
pub fn query_is_protected_process(handle: &OwnedHandle) -> bool {
    let mut protection: u8 = 0;
    let mut ret_len: u32 = 0;
    let status = unsafe {
        NtQueryInformationProcess(
            handle.as_raw(),
            PROCESS_PROTECTION_INFORMATION,
            (&mut protection as *mut u8).cast(),
            std::mem::size_of::<u8>() as u32,
            &mut ret_len,
        )
    };
    // Low 3 bits (`Type`) are non-zero for ProtectedLight (1) or Protected (2).
    status >= 0 && (protection & 0x07) != 0
}
