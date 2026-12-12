//! Sends signals with `kill(2)`.
//!
//! The system call sits in one branch-free shim (`kill_raw`); deciding
//! what its result means is done by the pure function `map_kill`.

use crate::traits::Signals;
use crate::types::{OsError, Pid, Sig};

/// Calls `kill(pid, sig)` and returns `(rc, errno)` unchanged.
///
/// `errno` is only meaningful when `rc == -1`. Branch-free: callers pass
/// a pid from [`raw_pid`], which is always greater than 1 (0 would mean
/// "my own process group", negative numbers a whole group, 1 is init).
/// Signal 0 sends nothing and only checks that the process exists.
pub(crate) fn kill_raw(pid: i32, sig: i32) -> (i32, i32) {
    // SAFETY: kill takes two plain integers and touches no memory we
    // own; it has no memory-safety preconditions.
    let rc = unsafe { libc::kill(pid, sig) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (rc, errno)
}

/// The pid as the `i32` the system calls take.
///
/// `Pid` already guarantees `1 < pid <= i32::MAX`, so the conversion
/// cannot fail. Should that ever stop being true, the fallback is
/// `i32::MAX`, a pid no process has; it can never become 0 or negative,
/// which `kill` would read as "a whole process group".
pub(crate) fn raw_pid(pid: Pid) -> i32 {
    i32::try_from(pid.get()).unwrap_or(i32::MAX)
}

/// The signal number for `sig`.
pub fn signal_number(sig: Sig) -> i32 {
    match sig {
        Sig::Term => libc::SIGTERM,
        Sig::Kill => libc::SIGKILL,
    }
}

/// Interprets the result of `kill`: only `rc == 0` is success; anything
/// else is an error carrying the shim's `errno`.
pub fn map_kill(rc: i32, errno: i32) -> Result<(), OsError> {
    if rc == 0 {
        Ok(())
    } else {
        Err(OsError::Errno { op: "kill", errno })
    }
}

/// Sends real signals to real processes.
#[derive(Debug, Clone, Copy)]
pub struct RealSignals;

impl Signals for RealSignals {
    fn send(&self, pid: Pid, sig: Sig) -> Result<(), OsError> {
        let (rc, errno) = kill_raw(raw_pid(pid), signal_number(sig));
        map_kill(rc, errno)
    }
}

#[cfg(test)]
#[path = "signals_tests.rs"]
mod tests;
