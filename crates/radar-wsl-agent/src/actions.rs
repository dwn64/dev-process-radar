//! Process termination inside WSL using `libc::kill` with PID-reuse verification
//! and bottom-up descendant tree killing via [`radar_core::ProcessTree`].

use radar_core::{ProcessOrigin, ProcessTree};

use crate::procfs::{read_proc_stat, ProcCollector};

/// Outcome of a Linux process kill or tree-kill request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillOutcome {
    pub ok: bool,
    pub message: String,
    pub affected_pids: Vec<u32>,
}

/// Terminate a Linux process (and optionally its entire descendant tree bottom-up).
///
/// Guards against PID reuse by verifying `/proc/<pid>/stat` field 22 (`starttime`) whenever
/// `start_time_ticks != 0`. Refuses to signal PID 0, PID 1, or the agent's own PID.
#[cfg(target_os = "linux")]
pub fn kill_process(
    distro: &str,
    pid: u32,
    start_time_ticks: u64,
    force: bool,
    tree: bool,
) -> KillOutcome {
    let self_pid = std::process::id();
    if pid <= 1 || pid > i32::MAX as u32 {
        return KillOutcome {
            ok: false,
            message: format!("Refused to terminate protected or out-of-range PID {pid}"),
            affected_pids: Vec::new(),
        };
    }
    if pid == self_pid {
        return KillOutcome {
            ok: false,
            message: format!("Refused to terminate radar-wsl-agent itself (PID {pid})"),
            affected_pids: Vec::new(),
        };
    }

    // Verify target process exists and matches starttime (PID-reuse guard).
    match verify_pid_starttime(pid, start_time_ticks) {
        Ok(()) => {}
        Err(msg) => {
            return KillOutcome {
                ok: false,
                message: msg,
                affected_pids: Vec::new(),
            };
        }
    }

    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    let sig_name = if force { "SIGKILL" } else { "SIGTERM" };

    if !tree {
        return match send_signal(pid, sig) {
            Ok(()) => KillOutcome {
                ok: true,
                message: format!("Sent {sig_name} to PID {pid}"),
                affected_pids: vec![pid],
            },
            Err(err) => KillOutcome {
                ok: false,
                message: format!("Failed to send {sig_name} to PID {pid}: {err}"),
                affected_pids: Vec::new(),
            },
        };
    }

    // Tree kill: snapshot processes, construct namespace-isolated tree, signal bottom-up.
    let mut collector = ProcCollector::new(distro);
    let processes = collector.collect_processes();
    let ptree = ProcessTree::build(&processes);
    let origin = ProcessOrigin::Wsl(distro.to_string());
    let mut targets = ptree.descendants_postorder(&origin, pid);

    if targets.is_empty() {
        // Fallback to single target if it vanished/reappeared between calls.
        targets.push(radar_core::ProcessIdentity::new(origin, pid, start_time_ticks));
    }

    let mut affected = Vec::new();
    let mut errors = Vec::new();

    for ident in targets {
        if ident.pid <= 1 || ident.pid == self_pid || ident.pid > i32::MAX as u32 {
            continue;
        }
        // Re-verify starttime for each process right before signaling.
        if let Err(reason) = verify_pid_starttime(ident.pid, ident.start_time_ticks) {
            // Skip already-exited descendants silently; record reuse mismatches.
            if reason.contains("reused") {
                errors.push(reason);
            }
            continue;
        }

        match send_signal(ident.pid, sig) {
            Ok(()) => affected.push(ident.pid),
            Err(err) if err.raw_os_error() == Some(libc::ESRCH) => {
                // Child already exited as a consequence of an earlier signal.
            }
            Err(err) => errors.push(format!("PID {}: {err}", ident.pid)),
        }
    }

    if affected.is_empty() && !errors.is_empty() {
        KillOutcome {
            ok: false,
            message: format!(
                "Failed to terminate process tree for PID {pid}: {}",
                errors.join("; ")
            ),
            affected_pids: Vec::new(),
        }
    } else if errors.is_empty() {
        KillOutcome {
            ok: true,
            message: format!(
                "Sent {sig_name} to {} process(es) in tree rooted at PID {pid}",
                affected.len()
            ),
            affected_pids: affected,
        }
    } else {
        KillOutcome {
            ok: true,
            message: format!(
                "Sent {sig_name} to {} process(es) (warnings: {})",
                affected.len(),
                errors.join("; ")
            ),
            affected_pids: affected,
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn kill_process(
    _distro: &str,
    _pid: u32,
    _start_time_ticks: u64,
    _force: bool,
    _tree: bool,
) -> KillOutcome {
    KillOutcome {
        ok: false,
        message: "Linux process termination is only supported on Linux".into(),
        affected_pids: Vec::new(),
    }
}

fn verify_pid_starttime(pid: u32, expected_ticks: u64) -> Result<(), String> {
    let Some(stat) = read_proc_stat(pid) else {
        return Err(format!("PID {pid} no longer exists"));
    };
    if expected_ticks != 0 && stat.starttime != expected_ticks {
        return Err(format!(
            "PID {pid} was reused (expected starttime={expected_ticks}, actual={}); aborted",
            stat.starttime
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn send_signal(pid: u32, sig: libc::c_int) -> std::io::Result<()> {
    let Ok(pid_t) = libc::pid_t::try_from(pid) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("PID {pid} overflows signed pid_t"),
        ));
    };
    if pid_t <= 1 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refused to signal protected PID {pid_t}"),
        ));
    }
    // SAFETY: `pid_t` is verified to be strictly > 1 (never 0, -1, or negative process group)
    // and `sig` is a standard POSIX signal constant.
    let rc = unsafe { libc::kill(pid_t, sig) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn refuses_protected_and_self_pids() {
        let res0 = kill_process("Ubuntu", 0, 0, false, false);
        assert!(!res0.ok);
        let res1 = kill_process("Ubuntu", 1, 0, false, false);
        assert!(!res1.ok);
        let res_overflow = kill_process("Ubuntu", u32::MAX, 0, true, false);
        assert!(!res_overflow.ok);
        let res_neg = kill_process("Ubuntu", (i32::MAX as u32) + 1, 0, true, false);
        assert!(!res_neg.ok);
        let res_self = kill_process("Ubuntu", std::process::id(), 0, true, false);
        assert!(!res_self.ok);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn kills_spawned_child_and_guards_starttime_mismatch() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let stat = read_proc_stat(pid).expect("read child stat");

        // Wrong starttime must be rejected without killing the child!
        let wrong = kill_process("Ubuntu", pid, stat.starttime.wrapping_add(999), true, false);
        assert!(!wrong.ok);
        assert!(wrong.message.contains("reused"));
        assert!(child.try_wait().unwrap().is_none(), "child must still be alive");

        // Matching starttime kills cleanly.
        let right = kill_process("Ubuntu", pid, stat.starttime, true, false);
        assert!(right.ok, "expected kill ok, got: {}", right.message);
        assert_eq!(right.affected_pids, vec![pid]);
        let _ = child.wait();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn kills_process_tree_bottom_up() {
        let mut parent = std::process::Command::new("/bin/sh")
            .args(["-c", "/bin/sleep 30 & wait"])
            .spawn()
            .expect("spawn parent shell");
        let parent_pid = parent.id();

        // Wait briefly for the child `/bin/sleep` to spawn.
        let mut child_pid = None;
        for _ in 0..40 {
            let mut collector = ProcCollector::new("Ubuntu");
            let procs = collector.collect_processes();
            if let Some(c) = procs.iter().find(|p| p.ppid == parent_pid) {
                child_pid = Some(c.pid);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let child_pid = child_pid.expect("expected child sleep process under shell");
        let stat = read_proc_stat(parent_pid).expect("read parent stat");

        let res = kill_process("Ubuntu", parent_pid, stat.starttime, true, true);
        assert!(res.ok, "tree kill should succeed: {}", res.message);
        // Bottom-up order: child before parent.
        let child_pos = res
            .affected_pids
            .iter()
            .position(|&p| p == child_pid)
            .expect("child PID should be in affected_pids");
        let parent_pos = res
            .affected_pids
            .iter()
            .position(|&p| p == parent_pid)
            .expect("parent PID should be in affected_pids");
        assert!(
            child_pos < parent_pos,
            "expected bottom-up kill order (child before parent), got {:?}",
            res.affected_pids
        );
        let _ = parent.wait();
    }
}
