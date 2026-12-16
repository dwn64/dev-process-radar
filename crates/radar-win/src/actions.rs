//! Safe Windows process termination (PID-reuse verified, bottom-up process tree kill,
//! graceful `WM_CLOSE`) and shell-injection-free Explorer location reveal.

use radar_core::{CoreError, ProcessOrigin};

/// Returns `true` for OS-critical or self PIDs that Dev Process Radar must never terminate.
#[inline]
pub fn is_protected_pid(pid: u32, current_pid: u32) -> bool {
    pid == 0 || pid == 4 || pid == current_pid
}

/// Sanitized Explorer launch target produced by [`build_explorer_target`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerTarget {
    pub path: String,
    pub select_file: bool,
}

/// Validate and normalize a Windows or WSL path for safe `explorer.exe` invocation without
/// shell interpolation.
pub fn build_explorer_target(
    path: &str,
    origin: &ProcessOrigin,
    select_file: bool,
) -> Result<ExplorerTarget, CoreError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(CoreError::NotFound("cannot open an empty path".into()));
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '\0' | '\r' | '\n' | '"'))
    {
        return Err(CoreError::Other(
            "path contains unsafe control or quote characters".into(),
        ));
    }

    let resolved = match origin {
        ProcessOrigin::Windows => trimmed
            .trim_start_matches(r"\\?\")
            .trim_start_matches(r"\??\")
            .replace('/', "\\"),
        ProcessOrigin::Wsl(distro) => {
            let clean_distro = distro.trim();
            if clean_distro.is_empty()
                || clean_distro
                    .chars()
                    .any(|c| matches!(c, '\0' | '\r' | '\n' | '"' | '\\' | '/'))
            {
                return Err(CoreError::WslError(format!(
                    "invalid WSL distro name: {distro}"
                )));
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with(r"\\wsl.localhost\") || lower.starts_with(r"\\wsl$\") {
                trimmed.replace('/', "\\")
            } else {
                let rel = trimmed.trim_start_matches('/').replace('/', "\\");
                if rel.is_empty() {
                    format!(r"\\wsl.localhost\{clean_distro}\")
                } else {
                    format!(r"\\wsl.localhost\{clean_distro}\{rel}")
                }
            }
        }
    };

    Ok(ExplorerTarget {
        path: resolved,
        select_file,
    })
}

/// Format the raw command-line argument passed directly to `explorer.exe` via `CommandExt::raw_arg`
/// when revealing a specific file (`/select,"<path>"`).
pub fn format_explorer_select_raw_arg(target_path: &str) -> String {
    format!("/select,\"{target_path}\"")
}

#[cfg(windows)]
mod win_impl {
    use std::collections::{HashMap, HashSet};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use radar_core::{
        filetime_to_unix_ms, ActionOutcome, CoreError, DevContext, KillMode, KillScope,
        ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree, TrustStatus,
    };
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, HANDLE, HWND, LPARAM,
        NTSTATUS, STILL_ACTIVE, TRUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SUSPEND_RESUME, PROCESS_SYNCHRONIZE,
        PROCESS_TERMINATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    use super::{build_explorer_target, format_explorer_select_raw_arg, is_protected_pid};
    use crate::collector::enumerate_windows_processes;
    use crate::handle::{open_process, query_process_create_time, OwnedHandle};
    use crate::nt_types::RawProcessEntry;

    type NtProcessControlFn = unsafe extern "system" fn(HANDLE) -> NTSTATUS;

    struct NtSuspendApi {
        suspend: Option<NtProcessControlFn>,
        resume: Option<NtProcessControlFn>,
    }

    fn nt_suspend_api() -> &'static NtSuspendApi {
        static API: OnceLock<NtSuspendApi> = OnceLock::new();
        API.get_or_init(|| {
            let ntdll: Vec<u16> = OsStr::new("ntdll.dll")
                .encode_wide()
                .chain(Some(0))
                .collect();
            let module = unsafe { GetModuleHandleW(ntdll.as_ptr()) };
            if module.is_null() {
                return NtSuspendApi {
                    suspend: None,
                    resume: None,
                };
            }

            let suspend = unsafe {
                GetProcAddress(module, c"NtSuspendProcess".as_ptr().cast()).map(|f| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, NtProcessControlFn>(
                        f,
                    )
                })
            };
            let resume = unsafe {
                GetProcAddress(module, c"NtResumeProcess".as_ptr().cast()).map(|f| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, NtProcessControlFn>(
                        f,
                    )
                })
            };

            NtSuspendApi { suspend, resume }
        })
    }

    fn suspend_handle(handle: &OwnedHandle) -> bool {
        if let Some(f) = nt_suspend_api().suspend {
            unsafe { f(handle.as_raw()) >= 0 }
        } else {
            false
        }
    }

    fn resume_handle(handle: &OwnedHandle) {
        if let Some(f) = nt_suspend_api().resume {
            unsafe {
                let _ = f(handle.as_raw());
            }
        }
    }

    /// Execute a safe PID-reuse-verified kill (`Graceful` or `Force`, `Single` or `ProcessTree`).
    pub fn kill_host_process(
        target: &ProcessIdentity,
        snapshot: &[ProcessInfo],
        mode: KillMode,
        scope: KillScope,
    ) -> Result<ActionOutcome, CoreError> {
        if !target.origin.is_windows() {
            return Err(CoreError::Unsupported(format!(
                "WindowsActionExecutor cannot terminate non-Windows origin {}",
                target.origin
            )));
        }

        let current_pid = std::process::id();
        if is_protected_pid(target.pid, current_pid) {
            return Err(CoreError::AccessDenied(format!(
                "Refusing to terminate protected PID {}",
                target.pid
            )));
        }

        match mode {
            KillMode::Graceful => kill_graceful(target, snapshot, scope, current_pid),
            KillMode::Force => kill_force(target, snapshot, scope, current_pid),
        }
    }

    fn system_explorer_exe_path() -> PathBuf {
        let win_dir = crate::trust::system_windows_directory()
            .unwrap_or_else(|| r"C:\Windows".to_string());
        Path::new(&win_dir).join("explorer.exe")
    }

    /// Open a folder or reveal a file in Windows Explorer without shell interpolation.
    pub fn open_folder(
        path: &str,
        origin: &ProcessOrigin,
        force_select: Option<bool>,
    ) -> Result<ActionOutcome, CoreError> {
        // Normalize first so we can inspect whether the target is an existing file on disk.
        let prelim = build_explorer_target(path, origin, false)?;
        let select_file = force_select.unwrap_or_else(|| Path::new(&prelim.path).is_file());
        let target = build_explorer_target(path, origin, select_file)?;

        let mut cmd = Command::new(system_explorer_exe_path());
        if target.select_file {
            cmd.raw_arg(format_explorer_select_raw_arg(&target.path));
        } else {
            cmd.arg(&target.path);
        }

        cmd.spawn()
            .map_err(|e| CoreError::Io(format!("failed to launch explorer.exe: {e}")))?;

        let verb = if target.select_file {
            "Revealed in Explorer"
        } else {
            "Opened in Explorer"
        };
        Ok(ActionOutcome::success(
            format!("{verb}: {}", target.path),
            Vec::new(),
        ))
    }

    fn raw_entries_to_lightweight_processes(entries: &[RawProcessEntry]) -> Vec<ProcessInfo> {
        entries
            .iter()
            .map(|e| ProcessInfo {
                pid: e.pid,
                ppid: e.ppid,
                origin: ProcessOrigin::Windows,
                name: e.name.clone(),
                exe_path: None,
                cmdline: None,
                cwd: None,
                cpu_percent: 0.0,
                memory_bytes: e.working_set_bytes,
                private_bytes: Some(e.private_bytes),
                thread_count: e.thread_count,
                handle_count: Some(e.handle_count),
                session_id: Some(e.session_id),
                start_time_ticks: e.create_time_100ns,
                created_at_ms: filetime_to_unix_ms(e.create_time_100ns),
                user: None,
                trust: TrustStatus::Unknown,
                signer: None,
                description: None,
                is_wow64: false,
                access_denied: false,
                is_system: false,
                ports: Vec::new(),
                dev: DevContext::default(),
            })
            .collect()
    }

    fn resolve_tree_postorder(
        target: &ProcessIdentity,
        snapshot: &[ProcessInfo],
        current_pid: u32,
        proc_buf: &mut Vec<u64>,
    ) -> Result<Vec<ProcessIdentity>, CoreError> {
        if let Ok(raw) = enumerate_windows_processes(proc_buf) {
            let live = raw_entries_to_lightweight_processes(&raw);
            if let Some(root) = live.iter().find(|p| p.pid == target.pid) {
                if !target.matches_live(root.pid, root.start_time_ticks) {
                    return Err(CoreError::PidReused {
                        pid: target.pid,
                        expected_ticks: target.start_time_ticks,
                        actual_ticks: root.start_time_ticks,
                    });
                }
                let tree = ProcessTree::build(&live);
                let mut order = tree.descendants_postorder(&ProcessOrigin::Windows, target.pid);
                order.retain(|id| !is_protected_pid(id.pid, current_pid));
                if !order.is_empty() {
                    return Ok(order);
                }
            }
        }

        let tree = ProcessTree::build(snapshot);
        let mut order = tree.descendants_postorder(&ProcessOrigin::Windows, target.pid);
        order.retain(|id| !is_protected_pid(id.pid, current_pid));
        if order.is_empty() {
            order.push(target.clone());
        }
        Ok(order)
    }

    fn verify_and_open(
        ident: &ProcessIdentity,
        primary_access: u32,
        fallback_access: Option<u32>,
    ) -> Result<(OwnedHandle, bool), CoreError> {
        let (handle, has_primary) = match open_process(primary_access, ident.pid) {
            Ok(h) => (h, true),
            Err(err) => {
                if let Some(fallback) = fallback_access {
                    match open_process(fallback, ident.pid) {
                        Ok(h) => (h, false),
                        Err(e2) => return Err(map_open_error(ident.pid, e2)),
                    }
                } else {
                    return Err(map_open_error(ident.pid, err));
                }
            }
        };

        if ident.start_time_ticks != 0 {
            let actual_ticks = query_process_create_time(&handle)
                .map_err(|err| map_open_error(ident.pid, err))?;
            if !ident.matches_live(ident.pid, actual_ticks) {
                return Err(CoreError::PidReused {
                    pid: ident.pid,
                    expected_ticks: ident.start_time_ticks,
                    actual_ticks,
                });
            }
        }

        Ok((handle, has_primary))
    }

    fn map_open_error(pid: u32, win_err: u32) -> CoreError {
        match win_err {
            ERROR_ACCESS_DENIED => CoreError::AccessDenied(format!(
                "access denied opening PID {pid} (Win32 error {win_err})"
            )),
            ERROR_INVALID_PARAMETER => {
                CoreError::NotFound(format!("PID {pid} no longer exists"))
            }
            other => CoreError::Io(format!("OpenProcess({pid}) failed with Win32 error {other}")),
        }
    }

    struct EnumCloseState {
        target_pids: HashSet<u32>,
        windows_signaled: usize,
        signaled_pids: HashSet<u32>,
    }

    unsafe extern "system" fn enum_windows_close_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam as *mut EnumCloseState);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid != 0
            && state.target_pids.contains(&win_pid)
            && PostMessageW(hwnd, WM_CLOSE, 0, 0) != 0
        {
            state.windows_signaled += 1;
            state.signaled_pids.insert(win_pid);
        }
        TRUE
    }

    fn kill_graceful(
        target: &ProcessIdentity,
        snapshot: &[ProcessInfo],
        scope: KillScope,
        current_pid: u32,
    ) -> Result<ActionOutcome, CoreError> {
        let mut proc_buf = Vec::new();
        let targets = match scope {
            KillScope::Single => vec![target.clone()],
            KillScope::ProcessTree => {
                resolve_tree_postorder(target, snapshot, current_pid, &mut proc_buf)?
            }
        };

        let mut verified_handles: Vec<(u32, OwnedHandle, bool)> = Vec::with_capacity(targets.len());
        let mut verified_pids = HashSet::with_capacity(targets.len());

        for ident in &targets {
            match verify_and_open(
                ident,
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                Some(PROCESS_QUERY_LIMITED_INFORMATION),
            ) {
                Ok((handle, can_wait)) => {
                    verified_pids.insert(ident.pid);
                    verified_handles.push((ident.pid, handle, can_wait));
                }
                Err(err) if ident.pid == target.pid => return Err(err),
                Err(_) => {
                    // Best-effort for descendants that already exited or were reused.
                }
            }
        }

        if verified_pids.is_empty() {
            return Err(CoreError::NotFound(format!(
                "PID {} is no longer running",
                target.pid
            )));
        }

        let mut state = EnumCloseState {
            target_pids: verified_pids,
            windows_signaled: 0,
            signaled_pids: HashSet::new(),
        };

        unsafe {
            EnumWindows(
                Some(enum_windows_close_proc),
                (&mut state as *mut EnumCloseState) as LPARAM,
            );
        }

        if state.windows_signaled == 0 {
            return Ok(ActionOutcome::failure(format!(
                "PID {} has no top-level windows to receive WM_CLOSE; use Force Kill for console or background processes",
                target.pid
            )));
        }

        // Wait briefly (up to 400 ms total) for signaled processes to exit gracefully.
        let deadline = Instant::now() + Duration::from_millis(400);
        let mut exited_pids = Vec::new();
        for (pid, handle, can_wait) in &verified_handles {
            if !state.signaled_pids.contains(pid) {
                continue;
            }
            if *can_wait {
                let remaining = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .min(400) as u32;
                let wait = unsafe { WaitForSingleObject(handle.as_raw(), remaining) };
                if wait == WAIT_OBJECT_0 {
                    exited_pids.push(*pid);
                }
            } else {
                let mut exit_code: u32 = 0;
                if unsafe { GetExitCodeProcess(handle.as_raw(), &mut exit_code) } != 0
                    && exit_code != STILL_ACTIVE as u32
                {
                    exited_pids.push(*pid);
                }
            }
        }

        let mut affected: Vec<u32> = state.signaled_pids.into_iter().collect();
        affected.sort_unstable();

        let msg = if exited_pids.len() == affected.len() {
            format!(
                "Gracefully closed {} process(es) via WM_CLOSE ({} window(s))",
                exited_pids.len(),
                state.windows_signaled
            )
        } else {
            format!(
                "Sent WM_CLOSE to {} window(s) across {} process(es) ({} exited immediately)",
                state.windows_signaled,
                affected.len(),
                exited_pids.len()
            )
        };

        Ok(ActionOutcome::success(msg, affected))
    }

    struct StagedTarget {
        pid: u32,
        handle: OwnedHandle,
        suspended: bool,
    }

    fn kill_force(
        target: &ProcessIdentity,
        snapshot: &[ProcessInfo],
        scope: KillScope,
        current_pid: u32,
    ) -> Result<ActionOutcome, CoreError> {
        if scope == KillScope::Single {
            let (handle, _) = verify_and_open(
                target,
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                None,
            )?;
            let ok = unsafe { TerminateProcess(handle.as_raw(), 1) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(map_open_error(target.pid, err));
            }
            return Ok(ActionOutcome::success(
                format!("Force-terminated PID {}", target.pid),
                vec![target.pid],
            ));
        }

        // System Informer-style tree kill:
        // 1. Discover post-order tree (deepest leaves first, root last).
        // 2. Open & verify root first, suspend it to halt supervisor respawns.
        // 3. Open, verify, and suspend descendants.
        // 4. Re-enumerate once to catch any race-window children and suspend them too.
        // 5. Terminate bottom-up (leaves first, root last); resume any handle whose terminate fails.
        let mut proc_buf = Vec::new();
        let initial_order = resolve_tree_postorder(target, snapshot, current_pid, &mut proc_buf)?;

        let primary_access =
            PROCESS_SUSPEND_RESUME | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
        let fallback_access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;

        // Open and verify root first.
        let (root_handle, root_can_suspend) =
            verify_and_open(target, primary_access, Some(fallback_access))?;
        let root_suspended = root_can_suspend && suspend_handle(&root_handle);

        let mut staged: HashMap<u32, StagedTarget> = HashMap::new();
        staged.insert(
            target.pid,
            StagedTarget {
                pid: target.pid,
                handle: root_handle,
                suspended: root_suspended,
            },
        );

        let mut skipped_denied = 0usize;
        for ident in &initial_order {
            if ident.pid == target.pid || staged.contains_key(&ident.pid) {
                continue;
            }
            match verify_and_open(ident, primary_access, Some(fallback_access)) {
                Ok((handle, can_suspend)) => {
                    let suspended = can_suspend && suspend_handle(&handle);
                    staged.insert(
                        ident.pid,
                        StagedTarget {
                            pid: ident.pid,
                            handle,
                            suspended,
                        },
                    );
                }
                Err(CoreError::AccessDenied(_)) => skipped_denied += 1,
                Err(_) => {}
            }
        }

        // Re-scan once after root suspension to capture any newly spawned children.
        let final_order = match resolve_tree_postorder(target, snapshot, current_pid, &mut proc_buf)
        {
            Ok(fresh_order) => {
                for ident in &fresh_order {
                    if staged.contains_key(&ident.pid) {
                        continue;
                    }
                    match verify_and_open(ident, primary_access, Some(fallback_access)) {
                        Ok((handle, can_suspend)) => {
                            let suspended = can_suspend && suspend_handle(&handle);
                            staged.insert(
                                ident.pid,
                                StagedTarget {
                                    pid: ident.pid,
                                    handle,
                                    suspended,
                                },
                            );
                        }
                        Err(CoreError::AccessDenied(_)) => skipped_denied += 1,
                        Err(_) => {}
                    }
                }
                fresh_order
            }
            Err(_) => initial_order,
        };

        // Build final bottom-up execution order (all leaves before root, root strictly last).
        let mut kill_sequence: Vec<u32> = Vec::with_capacity(staged.len());
        let mut seen = HashSet::with_capacity(staged.len());
        for ident in &final_order {
            if ident.pid != target.pid && staged.contains_key(&ident.pid) && seen.insert(ident.pid)
            {
                kill_sequence.push(ident.pid);
            }
        }
        // Append any remaining non-root staged PIDs (e.g. from initial scan) before root.
        for &pid in staged.keys() {
            if pid != target.pid && seen.insert(pid) {
                kill_sequence.push(pid);
            }
        }
        if staged.contains_key(&target.pid) {
            kill_sequence.push(target.pid);
        }

        let mut killed_pids = Vec::with_capacity(kill_sequence.len());
        let mut root_err: Option<CoreError> = None;

        for pid in kill_sequence {
            if let Some(item) = staged.remove(&pid) {
                let ok = unsafe { TerminateProcess(item.handle.as_raw(), 1) };
                if ok != 0 {
                    killed_pids.push(item.pid);
                } else {
                    let err = unsafe { GetLastError() };
                    if item.suspended {
                        resume_handle(&item.handle);
                    }
                    if item.pid == target.pid {
                        root_err = Some(map_open_error(item.pid, err));
                    } else if err == ERROR_ACCESS_DENIED {
                        skipped_denied += 1;
                    }
                }
            }
        }

        if let Some(err) = root_err {
            if killed_pids.is_empty() {
                return Err(err);
            }
            let msg = if skipped_denied > 0 {
                format!(
                    "Terminated {} child process(es), but failed to terminate root PID {}: {err} ({} child(ren) access denied)",
                    killed_pids.len(),
                    target.pid,
                    skipped_denied
                )
            } else {
                format!(
                    "Terminated {} child process(es), but failed to terminate root PID {}: {err}",
                    killed_pids.len(),
                    target.pid
                )
            };
            return Ok(ActionOutcome {
                ok: false,
                message: msg,
                affected_pids: killed_pids,
            });
        }

        let msg = if skipped_denied > 0 {
            format!(
                "Terminated process tree rooted at PID {} ({} process(es) killed, {} child(ren) access denied)",
                target.pid,
                killed_pids.len(),
                skipped_denied
            )
        } else {
            format!(
                "Terminated process tree rooted at PID {} ({} process(es) killed bottom-up)",
                target.pid,
                killed_pids.len()
            )
        };

        Ok(ActionOutcome::success(msg, killed_pids))
    }
}

#[cfg(windows)]
pub use win_impl::{kill_host_process, open_folder};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_critical_and_self_pids() {
        assert!(is_protected_pid(0, 9999));
        assert!(is_protected_pid(4, 9999));
        assert!(is_protected_pid(9999, 9999));
        assert!(!is_protected_pid(1234, 9999));
    }

    #[test]
    fn builds_safe_explorer_targets_for_windows_and_wsl() {
        let win = build_explorer_target(
            r"\\?\C:\Users\dev/work/app.exe",
            &ProcessOrigin::Windows,
            true,
        )
        .unwrap();
        assert_eq!(win.path, r"C:\Users\dev\work\app.exe");
        assert!(win.select_file);
        assert_eq!(
            format_explorer_select_raw_arg(&win.path),
            r#"/select,"C:\Users\dev\work\app.exe""#
        );

        let wsl = build_explorer_target(
            "/home/alice/projects/api",
            &ProcessOrigin::Wsl("Ubuntu-24.04".into()),
            false,
        )
        .unwrap();
        assert_eq!(wsl.path, r"\\wsl.localhost\Ubuntu-24.04\home\alice\projects\api");
        assert!(!wsl.select_file);

        // Rejects empty paths, quotes, NULs, and newlines (injection prevention).
        assert!(build_explorer_target("  ", &ProcessOrigin::Windows, false).is_err());
        assert!(build_explorer_target(r#"C:\foo" & calc.exe"#, &ProcessOrigin::Windows, true).is_err());
        assert!(build_explorer_target("C:\\foo\nbar", &ProcessOrigin::Windows, false).is_err());
        assert!(build_explorer_target("C:\\foo\0bar", &ProcessOrigin::Windows, false).is_err());
        assert!(
            build_explorer_target("/home", &ProcessOrigin::Wsl("bad\\distro".into()), false)
                .is_err()
        );
    }
}
