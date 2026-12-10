use std::{
    ffi::OsString,
    fs, io,
    os::unix::process::CommandExt,
    process::{Command, ExitCode, Stdio},
};

use nix::{
    errno::Errno,
    sched::{CloneFlags, unshare},
};
use rustix::{
    io::fcntl_dupfd_cloexec,
    process::{
        DumpableBehavior, Pid, Signal, WaitOptions, getegid, geteuid, getpid, getppid,
        set_dumpable_behavior, set_parent_process_death_signal, wait,
    },
};
use serde::{Deserialize, Serialize};

use super::{Report, Stage, WORKER_STATUS, send_control, setup_failed};

pub(super) const INIT: &str = "--xyn-namespace-init";
pub(super) const WORKER: &str = "--xyn-namespace-worker";

/// PID namespace state, independent of filesystem and network enforcement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessIsolation {
    #[default]
    Unverified,
    Applied,
    Unavailable {
        errno: i32,
    },
    Failed {
        errno: i32,
    },
}

fn errno(error: io::Error) -> i32 {
    error.raw_os_error().unwrap_or(libc::EIO)
}

pub(super) fn failed(mut report: Report, errno: i32) -> ExitCode {
    report.process_isolation = ProcessIsolation::Failed { errno };
    setup_failed(report, Stage::ProcessIsolation)
}

fn map_caller(uid: u32, gid: u32) -> io::Result<()> {
    // Keep the caller non-root after exec, so the worker acquires no namespace
    // capabilities and stays subject to the per-user process limit.
    let inside = |id| if id == 0 { 65534 } else { id };
    fs::write("/proc/self/uid_map", format!("{} {uid} 1\n", inside(uid)))?;
    fs::write("/proc/self/setgroups", "deny\n")?;
    fs::write("/proc/self/gid_map", format!("{} {gid} 1\n", inside(gid)))
}

/// O(argument bytes). The outer launcher keeps the supervisor's host process
/// group. Only its children enter the new PID namespace.
pub(super) fn start(args: &[OsString]) -> Result<ExitCode, ProcessIsolation> {
    let failed = |errno| ProcessIsolation::Failed { errno };
    let failed_io = |error| failed(errno(error));
    let parent = getppid();
    set_parent_process_death_signal(Some(Signal::KILL))
        .map_err(|error| failed(error.raw_os_error()))?;
    if parent.is_none() || getppid() != parent {
        return Err(failed(libc::ESRCH));
    }
    let launcher = std::env::current_exe().map_err(failed_io)?;
    let (uid, gid) = (geteuid().as_raw(), getegid().as_raw());
    match unshare(CloneFlags::CLONE_NEWUSER | CloneFlags::CLONE_NEWPID) {
        Ok(()) => {}
        Err(
            error @ (Errno::EPERM
            | Errno::EACCES
            | Errno::ENOSYS
            | Errno::EINVAL
            | Errno::ENOSPC
            | Errno::EUSERS),
        ) => {
            return Err(ProcessIsolation::Unavailable {
                errno: error as i32,
            });
        }
        Err(error) => return Err(failed(error as i32)),
    }
    map_caller(uid, gid).map_err(failed_io)?;
    let status = Command::new(launcher)
        .arg(INIT)
        .args(args)
        .stdin(Stdio::inherit())
        .status()
        .map_err(failed_io)?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(125)
    })
}

/// O(argument bytes + observed child exits). Once the tracked worker exits,
/// exiting PID 1 asks the kernel to kill and reap remaining namespace members.
pub(super) fn reap(args: impl Iterator<Item = OsString>, report: Report) -> ExitCode {
    let worker = (|| -> io::Result<_> {
        if getpid() != Pid::INIT {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        set_parent_process_death_signal(Some(Signal::KILL))?;
        set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
        let control = fcntl_dupfd_cloexec(io::stdin(), 3)?;
        let worker = Command::new(std::env::current_exe()?)
            // Keep worker-originated group signals confined to the worker group.
            // The supervisor still kills PID 1 via the launcher group.
            .process_group(0)
            .arg(WORKER)
            .args(args)
            .stdin(Stdio::inherit())
            .spawn()?;
        Ok((worker, control))
    })();
    let (worker, control) = match worker {
        Ok(worker) => worker,
        Err(error) => return failed(report, errno(error)),
    };
    loop {
        match wait(WaitOptions::empty()) {
            Ok(Some((pid, status))) if pid.as_raw_pid() as u32 == worker.id() => {
                return if send_control(control.into(), WORKER_STATUS, status.as_raw()).is_ok() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(125)
                };
            }
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => return ExitCode::from(125),
        }
    }
}
