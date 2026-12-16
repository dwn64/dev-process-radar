//! Cached Microsoft Authenticode, version-resource, and fast-path Windows trust classifier.
//!
//! - Fast path (0 µs): classifies Windows inbox directories (`System32`, `SysWOW64`,
//!   `SystemApps`, `WinSxS`, `Servicing`, `ImmersiveControlPanel`, Defender) immediately.
//! - Background verification (Windows only): runs `GetFileVersionInfoW`/`VerQueryValueW`,
//!   offline-only `WinVerifyTrust` (`WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE`),
//!   and `CryptQueryObject` signer extraction lazily on a dedicated low-overhead worker thread
//!   so collector ticks never stutter.

use std::collections::HashMap;

use radar_core::TrustStatus;

/// Cached trust, signer, and file-description metadata for a unique executable path.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrustInfo {
    pub trust: TrustStatus,
    pub signer: Option<String>,
    pub description: Option<String>,
}

/// Normalize a Windows executable path for consistent lowercased cache keys and prefix checks.
pub fn normalize_windows_path(path: &str) -> String {
    path.trim()
        .trim_start_matches(r"\\?\")
        .trim_start_matches(r"\??\")
        .replace('/', "\\")
        .to_ascii_lowercase()
}

/// Fast-path (zero-syscall) trust classification for inbox Windows system directories.
///
/// Returns `Some(TrustInfo)` for known OS-protected paths (`System32`, `SysWOW64`, `SystemApps`,
/// `WinSxS`, `Servicing`, `ImmersiveControlPanel`, `explorer.exe`, Windows Defender), or `None`
/// when full Authenticode / version inspection is appropriate.
pub fn classify_path_fast(exe_path: &str, system_root: Option<&str>) -> Option<TrustInfo> {
    let norm = normalize_windows_path(exe_path);
    if norm.is_empty() {
        return None;
    }

    if let Some(root) = system_root {
        let norm_root = normalize_windows_path(root);
        let root_clean = norm_root.trim_end_matches('\\');
        if !root_clean.is_empty() {
            const ROOT_SUBDIRS: &[&str] = &[
                r"\system32\",
                r"\syswow64\",
                r"\systemapps\",
                r"\winsxs\",
                r"\servicing\",
                r"\immersivecontrolpanel\",
            ];
            for sub in ROOT_SUBDIRS {
                if norm.starts_with(&format!("{root_clean}{sub}")) {
                    return Some(TrustInfo {
                        trust: TrustStatus::MicrosoftSigned,
                        signer: Some("Microsoft Windows".to_string()),
                        description: None,
                    });
                }
            }
            if norm == format!(r"{root_clean}\explorer.exe") {
                return Some(TrustInfo {
                    trust: TrustStatus::MicrosoftSigned,
                    signer: Some("Microsoft Windows".to_string()),
                    description: None,
                });
            }
        }
    }

    const SYSTEM_MARKERS: &[&str] = &[
        r"\windows\system32\",
        r"\windows\syswow64\",
        r"\windows\systemapps\",
        r"\windows\winsxs\",
        r"\windows\servicing\",
        r"\windows\immersivecontrolpanel\",
        r"\windows\explorer.exe",
        r"\programdata\microsoft\windows defender\",
        r"\program files\windows defender\",
    ];

    if SYSTEM_MARKERS.iter().any(|marker| norm.contains(marker)) {
        return Some(TrustInfo {
            trust: TrustStatus::MicrosoftSigned,
            signer: Some("Microsoft Windows".to_string()),
            description: None,
        });
    }

    None
}

/// Returns `true` if a signer display name or `CompanyName` identifies Microsoft.
pub fn is_microsoft_publisher(publisher: &str) -> bool {
    let lower = publisher.trim().to_ascii_lowercase();
    lower.contains("microsoft corporation")
        || lower.contains("microsoft windows")
        || lower == "microsoft"
        || lower.starts_with("microsoft ")
}

/// Cross-platform pure cache helper for unit testing and shared lookup logic.
#[derive(Debug, Default)]
pub struct PureTrustCache {
    system_root: Option<String>,
    entries: HashMap<String, TrustInfo>,
}

impl PureTrustCache {
    pub fn new(system_root: Option<String>) -> Self {
        Self {
            system_root,
            entries: HashMap::new(),
        }
    }

    pub fn get_or_fast_classify(&mut self, exe_path: &str) -> Option<&TrustInfo> {
        let key = normalize_windows_path(exe_path);
        if key.is_empty() {
            return None;
        }
        if !self.entries.contains_key(&key) {
            if let Some(fast) = classify_path_fast(&key, self.system_root.as_deref()) {
                self.entries.insert(key.clone(), fast);
            }
        }
        self.entries.get(&key)
    }

    pub fn insert(&mut self, exe_path: &str, info: TrustInfo) {
        let key = normalize_windows_path(exe_path);
        if !key.is_empty() {
            self.entries.insert(key, info);
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Safely derive an interior subslice of `data` from an FFI pointer and byte length without
/// creating unaligned or out-of-bounds references.
#[cfg(any(windows, test))]
pub(crate) fn slice_within_buffer(
    data: &[u8],
    ptr: *const core::ffi::c_void,
    byte_len: usize,
) -> Option<&[u8]> {
    if ptr.is_null() || byte_len == 0 {
        return None;
    }
    let rel = (ptr as usize).checked_sub(data.as_ptr() as usize)?;
    let end = rel.checked_add(byte_len)?;
    if end > data.len() {
        return None;
    }
    Some(&data[rel..end])
}

#[cfg(windows)]
mod win_impl {
    use std::collections::{HashMap, HashSet};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::{mpsc, Arc, Mutex};
    use std::thread::JoinHandle;

    use radar_core::TrustStatus;
    use windows_sys::Win32::Foundation::{
        ERROR_SUCCESS, INVALID_HANDLE_VALUE, TRUST_E_NOSIGNATURE,
    };
    use windows_sys::Win32::Security::Cryptography::{
        CertCloseStore, CertFindCertificateInStore, CertFreeCertificateContext, CertGetNameStringW,
        CryptMsgClose, CryptMsgGetParam, CryptQueryObject, CERT_CONTEXT, CERT_FIND_SUBJECT_CERT,
        CERT_INFO, CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
        CERT_QUERY_FORMAT_FLAG_BINARY, CERT_QUERY_OBJECT_FILE, CMSG_SIGNER_INFO,
        CMSG_SIGNER_INFO_PARAM, HCERTSTORE, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };
    use windows_sys::Win32::Security::WinTrust::{
        WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
        WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE,
        WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
        WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    use super::{
        classify_path_fast, is_microsoft_publisher, normalize_windows_path, slice_within_buffer,
        TrustInfo,
    };
    use crate::nt_types::{decode_utf16_slice, decode_utf16le_bytes};

    /// Maximum queued unverified paths to bound memory if thousands of short-lived EXEs spawn.
    const MAX_PENDING_PATHS: usize = 512;

    #[derive(Debug, Default)]
    struct SharedTrustState {
        cache: HashMap<String, TrustInfo>,
        pending: HashSet<String>,
    }

    /// Cached Windows Authenticode + version-resource verifier backed by a lazy worker thread.
    #[derive(Debug)]
    pub struct TrustCache {
        system_root: Option<String>,
        state: Arc<Mutex<SharedTrustState>>,
        tx: Option<mpsc::Sender<(String, String)>>,
        worker: Option<JoinHandle<()>>,
    }

    impl Default for TrustCache {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TrustCache {
        pub fn new() -> Self {
            let system_root = std::env::var("SystemRoot")
                .or_else(|_| std::env::var("WINDIR"))
                .ok();
            Self {
                system_root,
                state: Arc::new(Mutex::new(SharedTrustState::default())),
                tx: None,
                worker: None,
            }
        }

        /// Look up cached trust information for `exe_path`.
        ///
        /// Fast-path system directories resolve immediately in 0 µs. Other executables are queued
        /// once on the background verifier thread so ticks never stall on `WinVerifyTrust`.
        pub fn lookup(&mut self, exe_path: &str) -> TrustInfo {
            let key = normalize_windows_path(exe_path);
            if key.is_empty() {
                return TrustInfo::default();
            }

            // 1. Check shared cache first.
            if let Ok(state) = self.state.lock() {
                if let Some(info) = state.cache.get(&key) {
                    return info.clone();
                }
            }

            // 2. Fast-path OS system directories (0 µs).
            if let Some(fast) = classify_path_fast(&key, self.system_root.as_deref()) {
                if let Ok(mut state) = self.state.lock() {
                    state.pending.remove(&key);
                    state.cache.insert(key, fast.clone());
                }
                return fast;
            }

            // 3. Queue background Authenticode + version inspection once per unique path.
            let should_send = if let Ok(mut state) = self.state.lock() {
                !state.cache.contains_key(&key)
                    && state.pending.len() < MAX_PENDING_PATHS
                    && state.pending.insert(key.clone())
            } else {
                false
            };

            if should_send {
                self.ensure_worker();
                let sent = self
                    .tx
                    .as_ref()
                    .is_some_and(|tx| tx.send((key.clone(), exe_path.to_string())).is_ok());
                if !sent {
                    if let Ok(mut state) = self.state.lock() {
                        state.pending.remove(&key);
                    }
                }
            }

            TrustInfo::default()
        }

        fn ensure_worker(&mut self) {
            if self.tx.is_some() {
                return;
            }
            let (tx, rx) = mpsc::channel::<(String, String)>();
            let state = Arc::clone(&self.state);
            let handle = std::thread::Builder::new()
                .name("radar-win-trust".to_string())
                .spawn(move || {
                    while let Ok((key, raw_path)) = rx.recv() {
                        let info = verify_executable(&raw_path);
                        if let Ok(mut guard) = state.lock() {
                            guard.pending.remove(&key);
                            guard.cache.insert(key, info);
                        }
                    }
                })
                .ok();

            if handle.is_some() {
                self.tx = Some(tx);
                self.worker = handle;
            }
        }
    }

    impl Drop for TrustCache {
        fn drop(&mut self) {
            // Closing the channel causes the background worker loop to exit cleanly.
            self.tx.take();
            let _ = self.worker.take();
        }
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn verify_executable(exe_path: &str) -> TrustInfo {
        let wide = to_wide_nul(exe_path);
        let (company_name, file_description) = read_version_strings(&wide);

        let verify_status = verify_authenticode_offline(&wide);
        if verify_status == ERROR_SUCCESS as i32 {
            let signer = extract_signer_display_name(&wide).or(company_name.clone());
            let is_ms = signer
                .as_deref()
                .map(is_microsoft_publisher)
                .unwrap_or(false)
                || company_name
                    .as_deref()
                    .map(is_microsoft_publisher)
                    .unwrap_or(false);
            return TrustInfo {
                trust: if is_ms {
                    TrustStatus::MicrosoftSigned
                } else {
                    TrustStatus::VerifiedVendor
                },
                signer,
                description: file_description,
            };
        }

        // Classify explicit no-signature and signature/certificate errors (0x8009xxxx / 0x800Bxxxx)
        // as Unsigned; transient file-open/sharing errors remain Unknown.
        let status_u32 = verify_status as u32;
        let is_crypto_or_trust_err = verify_status == TRUST_E_NOSIGNATURE
            || (status_u32 & 0xFFFF_0000) == 0x800B_0000
            || (status_u32 & 0xFFFF_0000) == 0x8009_0000;
        let trust = if is_crypto_or_trust_err {
            TrustStatus::Unsigned
        } else {
            TrustStatus::Unknown
        };

        TrustInfo {
            trust,
            signer: company_name,
            description: file_description,
        }
    }

    /// Run offline-only `WinVerifyTrust` (`WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE`)
    /// and unconditionally release `hWVTStateData` with `WTD_STATEACTION_CLOSE`.
    fn verify_authenticode_offline(wide_path: &[u16]) -> i32 {
        let mut file_info = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: wide_path.as_ptr(),
            hFile: std::ptr::null_mut(),
            pgKnownSubject: std::ptr::null_mut(),
        };

        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            pPolicyCallbackData: std::ptr::null_mut(),
            pSIPClientData: std::ptr::null_mut(),
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 {
                pFile: &mut file_info,
            },
            dwStateAction: WTD_STATEACTION_VERIFY,
            hWVTStateData: std::ptr::null_mut(),
            pwszURLReference: std::ptr::null_mut(),
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
            dwUIContext: 0,
            pSignatureSettings: std::ptr::null_mut(),
        };

        // SAFETY: `data` and `file_info` remain live for the duration of both calls.
        // Per MSDN, `INVALID_HANDLE_VALUE` signals silent / non-interactive verification.
        let status = unsafe {
            WinVerifyTrust(
                INVALID_HANDLE_VALUE,
                &mut action,
                (&mut data as *mut WINTRUST_DATA).cast(),
            )
        };

        // Always close state data to avoid WVT handle/memory leaks.
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        unsafe {
            let _ = WinVerifyTrust(
                INVALID_HANDLE_VALUE,
                &mut action,
                (&mut data as *mut WINTRUST_DATA).cast(),
            );
        }

        status
    }

    struct CertStoreGuard(HCERTSTORE);
    impl Drop for CertStoreGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CertCloseStore(self.0, 0);
                }
            }
        }
    }

    struct CryptMsgGuard(*mut core::ffi::c_void);
    impl Drop for CryptMsgGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CryptMsgClose(self.0);
                }
            }
        }
    }

    struct CertContextGuard(*mut CERT_CONTEXT);
    impl Drop for CertContextGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CertFreeCertificateContext(self.0);
                }
            }
        }
    }

    /// Extract the embedded Authenticode signer's simple display name via `CryptQueryObject`.
    fn extract_signer_display_name(wide_path: &[u16]) -> Option<String> {
        let mut encoding = 0u32;
        let mut content_type = 0u32;
        let mut format_type = 0u32;
        let mut store: HCERTSTORE = std::ptr::null_mut();
        let mut msg: *mut core::ffi::c_void = std::ptr::null_mut();

        let ok = unsafe {
            CryptQueryObject(
                CERT_QUERY_OBJECT_FILE,
                wide_path.as_ptr().cast(),
                CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
                CERT_QUERY_FORMAT_FLAG_BINARY,
                0,
                &mut encoding,
                &mut content_type,
                &mut format_type,
                &mut store,
                &mut msg,
                std::ptr::null_mut(),
            )
        };
        let _store_guard = CertStoreGuard(store);
        let _msg_guard = CryptMsgGuard(msg);

        if ok == 0 || store.is_null() || msg.is_null() {
            return None;
        }

        let mut signer_info_len = 0u32;
        let ok = unsafe {
            CryptMsgGetParam(
                msg,
                CMSG_SIGNER_INFO_PARAM,
                0,
                std::ptr::null_mut(),
                &mut signer_info_len,
            )
        };
        if ok == 0 || (signer_info_len as usize) < std::mem::size_of::<CMSG_SIGNER_INFO>() {
            return None;
        }

        let mut signer_buf = vec![0u8; signer_info_len as usize];
        let ok = unsafe {
            CryptMsgGetParam(
                msg,
                CMSG_SIGNER_INFO_PARAM,
                0,
                signer_buf.as_mut_ptr().cast(),
                &mut signer_info_len,
            )
        };
        if ok == 0 {
            return None;
        }

        // SAFETY: `signer_buf.len() >= size_of::<CMSG_SIGNER_INFO>()`.
        let signer_info =
            unsafe { std::ptr::read_unaligned(signer_buf.as_ptr() as *const CMSG_SIGNER_INFO) };

        let mut cert_info: CERT_INFO = unsafe { std::mem::zeroed() };
        cert_info.Issuer = signer_info.Issuer;
        cert_info.SerialNumber = signer_info.SerialNumber;

        let cert_ctx = unsafe {
            CertFindCertificateInStore(
                store,
                X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                0,
                CERT_FIND_SUBJECT_CERT,
                (&cert_info as *const CERT_INFO).cast(),
                std::ptr::null(),
            )
        };
        let _cert_guard = CertContextGuard(cert_ctx);
        if cert_ctx.is_null() {
            return None;
        }

        let needed = unsafe {
            CertGetNameStringW(
                cert_ctx,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            )
        };
        if needed <= 1 || needed > 4096 {
            return None;
        }

        let mut name_buf = vec![0u16; needed as usize];
        let written = unsafe {
            CertGetNameStringW(
                cert_ctx,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                std::ptr::null(),
                name_buf.as_mut_ptr(),
                needed,
            )
        };
        if written <= 1 {
            return None;
        }

        let valid_len = (written as usize).min(name_buf.len());
        let decoded = decode_utf16_slice(&name_buf[..valid_len]);
        if decoded.trim().is_empty() {
            None
        } else {
            Some(decoded.trim().to_string())
        }
    }

    /// Read `(CompanyName, FileDescription)` from a PE file's `VS_VERSIONINFO` resource.
    fn read_version_strings(wide_path: &[u16]) -> (Option<String>, Option<String>) {
        let mut handle = 0u32;
        let size = unsafe { GetFileVersionInfoSizeW(wide_path.as_ptr(), &mut handle) };
        if size == 0 || size > 4 * 1024 * 1024 {
            return (None, None);
        }

        let mut data = vec![0u8; size as usize];
        let ok = unsafe {
            GetFileVersionInfoW(wide_path.as_ptr(), 0, size, data.as_mut_ptr().cast())
        };
        if ok == 0 {
            return (None, None);
        }

        let mut translations: Vec<(u16, u16)> = Vec::new();
        let trans_sub = to_wide_nul(r"\VarFileInfo\Translation");
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if unsafe { VerQueryValueW(data.as_ptr().cast(), trans_sub.as_ptr(), &mut ptr, &mut len) }
            != 0
            && len >= 4
        {
            if let Some(bytes) = slice_within_buffer(&data, ptr, len as usize) {
                for &[l0, l1, c0, c1] in bytes.as_chunks::<4>().0.iter().take(8) {
                    translations.push((u16::from_ne_bytes([l0, l1]), u16::from_ne_bytes([c0, c1])));
                }
            }
        }
        // Standard US-English Unicode / ANSI fallbacks.
        translations.push((0x0409, 0x04B0));
        translations.push((0x0409, 0x04E4));

        let mut company = None;
        let mut description = None;

        for (lang, cp) in translations {
            if company.is_none() {
                company = query_ver_string(&data, lang, cp, "CompanyName");
            }
            if description.is_none() {
                description = query_ver_string(&data, lang, cp, "FileDescription");
            }
            if company.is_some() && description.is_some() {
                break;
            }
        }

        (company, description)
    }

    fn query_ver_string(data: &[u8], lang: u16, cp: u16, field: &str) -> Option<String> {
        let sub = to_wide_nul(&format!(r"\StringFileInfo\{lang:04X}{cp:04X}\{field}"));
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let ok = unsafe { VerQueryValueW(data.as_ptr().cast(), sub.as_ptr(), &mut ptr, &mut len) };
        if ok == 0 || ptr.is_null() || len == 0 || len > 4096 {
            return None;
        }
        let byte_len = (len as usize).checked_mul(2)?;
        let bytes = slice_within_buffer(data, ptr, byte_len)?;
        let text = decode_utf16le_bytes(bytes);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

#[cfg(windows)]
pub use win_impl::TrustCache;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_classifies_windows_system_directories() {
        for path in [
            r"C:\Windows\System32\svchost.exe",
            r"\\?\C:\Windows\SysWOW64\dllhost.exe",
            r"C:\Windows\SystemApps\Microsoft.Windows.Search_cw5n1h2txyewy\SearchApp.exe",
            r"C:\Windows\WinSxS\amd64_microsoft-windows-servicingstack\TiWorker.exe",
            r"C:\Windows\explorer.exe",
            r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18\MsMpEng.exe",
            r"D:\WinOS\System32\lsass.exe",
        ] {
            let root = if path.starts_with("D:") {
                Some(r"D:\WinOS")
            } else {
                Some(r"C:\Windows")
            };
            let info = classify_path_fast(path, root)
                .unwrap_or_else(|| panic!("expected fast-path MicrosoftSigned for {path}"));
            assert_eq!(info.trust, TrustStatus::MicrosoftSigned);
        }
    }

    #[test]
    fn leaves_developer_and_third_party_paths_for_authenticode() {
        for path in [
            r"C:\Program Files\nodejs\node.exe",
            r"C:\Users\dev\.cargo\bin\cargo.exe",
            r"C:\Users\dev\AppData\Local\Programs\Microsoft VS Code\Code.exe",
            r"C:\Program Files\Docker\Docker\Docker Desktop.exe",
        ] {
            assert!(
                classify_path_fast(path, Some(r"C:\Windows")).is_none(),
                "path should not be fast-path classified as OS inbox noise: {path}"
            );
        }
    }

    #[test]
    fn detects_microsoft_publishers_and_caches_case_insensitively() {
        assert!(is_microsoft_publisher("Microsoft Corporation"));
        assert!(is_microsoft_publisher("Microsoft Windows"));
        assert!(is_microsoft_publisher("Microsoft Windows Publisher"));
        assert!(!is_microsoft_publisher("OpenJS Foundation"));
        assert!(!is_microsoft_publisher("Docker Inc"));

        let mut cache = PureTrustCache::new(Some(r"C:\Windows".into()));
        let hit1 = cache
            .get_or_fast_classify(r"C:\WINDOWS\System32\SVCHOST.EXE")
            .unwrap()
            .clone();
        assert_eq!(hit1.trust, TrustStatus::MicrosoftSigned);
        assert_eq!(cache.len(), 1);

        // Same path in different casing hits existing cache entry.
        let hit2 = cache
            .get_or_fast_classify(r"c:/windows/system32/svchost.exe")
            .unwrap();
        assert_eq!(hit2.trust, TrustStatus::MicrosoftSigned);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn validates_version_info_interior_pointers_without_alignment_ub() {
        // Odd byte offset (+1) holds UTF-16LE "MS\0" cleanly without &[u16] alignment UB.
        let data: Vec<u8> = vec![0xAA, b'M', 0, b'S', 0, 0, 0, 0xBB];
        let odd_ptr = unsafe { data.as_ptr().add(1).cast() };
        let sub = slice_within_buffer(&data, odd_ptr, 6).unwrap();
        assert_eq!(crate::nt_types::decode_utf16le_bytes(sub), "MS");

        // Rejects null, zero-len, OOB pointer, OOB length, and overflow.
        assert!(slice_within_buffer(&data, std::ptr::null(), 4).is_none());
        assert!(slice_within_buffer(&data, odd_ptr, 0).is_none());
        assert!(slice_within_buffer(&data, odd_ptr, 8).is_none());
        assert!(slice_within_buffer(&data, odd_ptr, usize::MAX).is_none());
        assert!(slice_within_buffer(&data, 0x1000 as *const core::ffi::c_void, 2).is_none());
    }
}
