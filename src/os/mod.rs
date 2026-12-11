//! Real OS adapters. The only place (with `main.rs`) allowed `unsafe`:
//! each system call sits in a small branch-free shim, and all decisions
//! about its result live in safe code.

pub mod clock;
pub mod launchd;
pub mod lock;
pub mod logsearch;
pub mod procs;
pub mod signals;

/// Sends `sig` to every process in group `pgid`.
///
/// Returns `(rc, errno)` straight from the system call; `errno` is only
/// meaningful when `rc == -1`. Branch-free: callers must check that
/// `pgid > 1` first (0 means "my own group", 1 is init's).
pub(crate) fn killpg_raw(pgid: i32, sig: i32) -> (i32, i32) {
    // SAFETY: killpg takes two plain integers and touches no memory we
    // own; it has no memory-safety preconditions.
    let rc = unsafe { libc::killpg(pgid, sig) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (rc, errno)
}
