//! Reads facts about another process with `libproc`: memory footprint,
//! start time, user id and executable path.
//!
//! The restart sequence uses these facts to make sure it only ever
//! signals the real `fseventsd`, so nothing here guesses: each system
//! call sits in a branch-free shim that returns the raw result, and a
//! pure `map_*` function turns anything but a clear success into an
//! error. A value from a failed call is never used.

use crate::os::signals::{kill_raw, raw_pid};
use crate::traits::{Procs, Snapshot};
use crate::types::{OsError, Pid, UtcMicros};

/// Size of `proc_bsdinfo` as the `i32` that `proc_pidinfo` takes and
/// returns. A successful call returns exactly this many bytes.
pub(crate) const BSDINFO_SIZE: i32 = size_of::<libc::proc_bsdinfo>() as i32;

/// Size of the buffer `proc_pidpath` fills (4096 bytes).
const PATH_BUF_SIZE: u32 = libc::PROC_PIDPATHINFO_MAXSIZE as u32;

/// Microseconds in one second.
const MICROS_PER_SEC: u64 = 1_000_000;

/// Calls `proc_pid_rusage(pid, RUSAGE_INFO_V4)`.
///
/// Returns `(rc, errno, ri_phys_footprint)`. `rc` is 0 on success;
/// `errno` is only meaningful when it is not. Branch-free.
pub(crate) fn rusage_raw(pid: i32) -> (i32, i32, u64) {
    // SAFETY: rusage_info_v4 holds only integers and byte arrays, so
    // all-zero bytes are a valid value.
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is a live, writable rusage_info_v4, which is
    // exactly what the kernel fills for flavor RUSAGE_INFO_V4. (libc
    // declares the parameter as `*mut rusage_info_t`; the C function
    // takes a pointer to the struct, hence the cast.)
    let rc = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, (&raw mut info).cast()) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (rc, errno, info.ri_phys_footprint)
}

/// Calls `proc_pidinfo(pid, PROC_PIDTBSDINFO)`.
///
/// Returns `(rc, errno, pbi_start_tvsec, pbi_start_tvusec, pbi_uid)`.
/// `rc` is the number of bytes written: [`BSDINFO_SIZE`] on success.
/// Branch-free.
pub(crate) fn bsdinfo_raw(pid: i32) -> (i32, i32, u64, u64, u32) {
    // SAFETY: proc_bsdinfo holds only integers and byte arrays, so
    // all-zero bytes are a valid value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is a live, writable proc_bsdinfo and the size
    // passed is its exact size, so the kernel cannot write past it.
    let rc = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut info).cast(),
            BSDINFO_SIZE,
        )
    };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (
        rc,
        errno,
        info.pbi_start_tvsec,
        info.pbi_start_tvusec,
        info.pbi_uid,
    )
}

/// Calls `proc_pidpath(pid)`.
///
/// Returns `(rc, errno, buffer)`. `rc` is the path's length in bytes,
/// or 0 or less on failure; the buffer is returned whole. Branch-free.
pub(crate) fn pidpath_raw(pid: i32) -> (i32, i32, Vec<u8>) {
    let mut buf = vec![0u8; PATH_BUF_SIZE as usize];
    // SAFETY: the buffer is live and writable for PATH_BUF_SIZE bytes,
    // the size passed, so the kernel cannot write past it.
    let rc = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), PATH_BUF_SIZE) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (rc, errno, buf)
}

/// Interprets `proc_pid_rusage`: only `rc == 0` yields the footprint.
pub fn map_footprint(rc: i32, errno: i32, footprint: u64) -> Result<u64, OsError> {
    if rc == 0 {
        Ok(footprint)
    } else {
        Err(OsError::Errno {
            op: "proc_pid_rusage",
            errno,
        })
    }
}

/// Interprets `proc_pidinfo`: returns `(start, uid)`.
///
/// Both succeed only when `rc` is exactly the size of `proc_bsdinfo`.
/// Any other `rc` is an error with the shim's `errno` (as a normal user
/// asking about fseventsd: `rc == 0`, `errno == EPERM`). A start time
/// that does not fit (microseconds of a second or more, or a value too
/// large for `UtcMicros`) is refused on its own; the uid is unaffected.
pub fn map_bsdinfo(
    rc: i32,
    errno: i32,
    sec: u64,
    usec: u64,
    uid: u32,
) -> (Result<UtcMicros, OsError>, Result<u32, OsError>) {
    if rc != BSDINFO_SIZE {
        let failed = OsError::Errno {
            op: "proc_pidinfo",
            errno,
        };
        return (Err(failed.clone()), Err(failed));
    }
    (start_micros(sec, usec), Ok(uid))
}

/// Combines seconds and microseconds into one `UtcMicros`, refusing
/// values that are out of range instead of wrapping around.
fn start_micros(sec: u64, usec: u64) -> Result<UtcMicros, OsError> {
    let micros = if usec < MICROS_PER_SEC {
        sec.checked_mul(MICROS_PER_SEC)
            .and_then(|whole| whole.checked_add(usec))
            .and_then(|total| i64::try_from(total).ok())
    } else {
        None
    };
    micros.map(UtcMicros).ok_or(OsError::Parse {
        what: "process start time",
        detail: format!("{sec} s {usec} us"),
    })
}

/// Interprets `proc_pidpath`: the first `rc` bytes of `buf` are the
/// path. An `rc` of 0 or less, or larger than the buffer, is an error.
pub fn map_path(rc: i32, errno: i32, mut buf: Vec<u8>) -> Result<Vec<u8>, OsError> {
    match usize::try_from(rc) {
        Ok(len) if len > 0 && len <= buf.len() => {
            buf.truncate(len);
            Ok(buf)
        }
        _ => Err(OsError::Errno {
            op: "proc_pidpath",
            errno,
        }),
    }
}

/// Interprets `kill(pid, 0)`: the process exists if the call succeeded,
/// or if it was refused with EPERM (it exists but belongs to someone
/// else). Anything else, including "no such process", means not alive.
pub fn alive_from_kill(rc: i32, errno: i32) -> bool {
    rc == 0 || errno == libc::EPERM
}

/// Whether the process with raw id `pid` exists. Sends signal 0, which
/// delivers nothing.
fn is_alive_raw(pid: i32) -> bool {
    let (rc, errno) = kill_raw(pid, 0);
    alive_from_kill(rc, errno)
}

/// Reads real process information from the kernel.
#[derive(Debug, Clone, Copy)]
pub struct RealProcs;

impl Procs for RealProcs {
    fn snapshot(&self, pid: Pid) -> Snapshot {
        let pid = raw_pid(pid);
        let (rc, errno, footprint) = rusage_raw(pid);
        let footprint = map_footprint(rc, errno, footprint);
        let (rc, errno, sec, usec, uid) = bsdinfo_raw(pid);
        let (start, uid) = map_bsdinfo(rc, errno, sec, usec, uid);
        let (rc, errno, buf) = pidpath_raw(pid);
        let exe_path = map_path(rc, errno, buf);
        Snapshot {
            footprint,
            start,
            uid,
            exe_path,
        }
    }

    fn is_alive(&self, pid: Pid) -> bool {
        is_alive_raw(raw_pid(pid))
    }
}

#[cfg(test)]
#[path = "procs_tests.rs"]
mod tests;
