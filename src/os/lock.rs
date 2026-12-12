//! The single-instance lock: an exclusive `flock` on a file that only
//! its owner (root, in production) can open, kept in a directory that
//! only its owner can get into.
//!
//! On macOS `flock` grants an exclusive lock even on a read-only
//! descriptor, so a lock file any user can read would let any user hold
//! the lock and keep the daemon from starting. The file is therefore
//! created with mode 0600 and, once open, checked with `fstat`: it must
//! be a regular file, owned by the expected user, with no group or
//! other permission bits and exactly one hard link. A file that fails a
//! check is never locked and never changed (no `chmod`, no unlink): it
//! might be a hard link to some other file.
//!
//! Why the directory exists: the link-count check can be turned
//! against the daemon. Any user may make a hard link to a file they can
//! reach by path, even one they cannot open. A lock file directly in
//! `/var/run` could be linked from `/tmp` (the same volume); it would
//! then have two links, be refused, and every later start would run
//! without the lock. Inside a directory of mode 0700 nobody but the
//! owner can reach the file, so nobody else can link it.
//!
//! macOS empties `/var/run` at every boot, so the daemon creates the
//! directory itself (`mkdir` with mode 0700). It then opens it without
//! following a symlink, checks through that descriptor that it is a
//! directory owned by the expected user with no group or other
//! permission bits, and opens the lock file relative to the same
//! descriptor (`openat`), so the directory that was checked is the one
//! that is used. A directory that fails a check is never changed (no
//! `chmod`, no `chown`, no removal) and nothing is created in it.
//!
//! Each system call sits in a branch-free shim that returns the raw
//! result; the pure `map_*` functions, [`classify_lock_dir`] and
//! [`classify_lock`] hold every decision, and only a clear success
//! counts as success.

use crate::types::OsError;
use std::ffi::{CStr, CString};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

/// Permissions for a newly created lock directory: owner only.
const DIR_CREATE_MODE: libc::mode_t = 0o700;

/// Flags for opening the lock directory: it must be a directory, a
/// symlink as the last path component is refused, and the descriptor is
/// not passed on to child processes.
const DIR_OPEN_FLAGS: i32 = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// Flags for opening the lock file: create it if missing, refuse a
/// symlink as the last path component, and do not pass the descriptor
/// on to child processes.
const OPEN_FLAGS: i32 = libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// Permissions for a newly created lock file: owner read/write only.
const CREATE_MODE: libc::c_uint = 0o600;

/// The group and other permission bits; none may be set.
const GROUP_OTHER_BITS: u32 = 0o077;

/// All permission bits, including setuid, setgid and sticky.
const PERMISSION_BITS: libc::mode_t = 0o7777;

/// Why the lock is skipped when the directory or the file cannot be
/// created or opened for lack of permission.
const NOT_ROOT_REASON: &str = "not running as root; the lock is skipped";

/// Why the lock is skipped when the lock directory's path leads to a
/// symlink or to something that is not a directory.
const DIR_NOT_A_DIRECTORY: &str = "the lock directory is a symlink or not a directory";

/// The facts about the open lock directory that decide whether to
/// trust it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirStat {
    /// It is a directory.
    pub is_dir: bool,
    /// The user id that owns it.
    pub uid: u32,
    /// Its permission bits (including setuid, setgid and sticky).
    pub mode: u32,
}

/// The facts about the open lock file that decide whether to trust it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockStat {
    /// It is a regular file (not a directory, FIFO, device, ...).
    pub is_regular: bool,
    /// The user id that owns it.
    pub uid: u32,
    /// Its permission bits (including setuid, setgid and sticky).
    pub mode: u32,
    /// How many hard links (names) it has.
    pub nlink: u64,
}

/// The verdict on an open lock directory or lock file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockCheck {
    /// It is safe to use.
    Ours,
    /// It must not be used or changed; the text says why.
    NotOurs(&'static str),
}

/// Decides whether the open lock directory is ours.
///
/// It is ours only if it is a directory, owned by `owner_uid`, with no
/// group or other permission bits: then no other user can reach the
/// lock file inside it. This only looks; it never changes the
/// directory.
pub fn classify_lock_dir(st: &DirStat, owner_uid: u32) -> LockCheck {
    if !st.is_dir {
        LockCheck::NotOurs(DIR_NOT_A_DIRECTORY)
    } else if st.uid != owner_uid {
        LockCheck::NotOurs("the lock directory is not owned by the expected user")
    } else if st.mode & GROUP_OTHER_BITS != 0 {
        LockCheck::NotOurs("the lock directory is accessible by group or others")
    } else {
        LockCheck::Ours
    }
}

/// True if `name` is a single path component that stays inside the
/// directory it is opened in: not empty, not `.` or `..`, and with no
/// `/`. (`openat` would resolve `../x` or an absolute name outside the
/// directory that was checked.)
pub fn lock_name_is_plain(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

/// Decides whether the open lock file is ours.
///
/// It is ours only if it is a regular file, owned by `owner_uid`, with
/// no group or other permission bits and exactly one hard link. This
/// only looks; it never changes the file.
pub fn classify_lock(st: &LockStat, owner_uid: u32) -> LockCheck {
    if !st.is_regular {
        LockCheck::NotOurs("the lock file is not a regular file")
    } else if st.uid != owner_uid {
        LockCheck::NotOurs("the lock file is not owned by the expected user")
    } else if st.mode & GROUP_OTHER_BITS != 0 {
        LockCheck::NotOurs("the lock file is accessible by group or others")
    } else if st.nlink != 1 {
        LockCheck::NotOurs("the lock file does not have exactly one hard link")
    } else {
        LockCheck::Ours
    }
}

/// The result of trying to take the single-instance lock.
#[derive(Debug)]
pub enum LockOutcome {
    /// The lock is held for as long as this descriptor stays open;
    /// dropping it (or exiting) releases the lock.
    Held(OwnedFd),
    /// Another process holds the lock.
    Contended,
    /// No lock was taken; the text says why. The caller logs it and
    /// runs without the lock.
    Unlocked(String),
}

/// Calls `mkdir(dir, 0700)`.
///
/// Returns `(rc, errno)`; `errno` is only meaningful when `rc` is not
/// 0. Branch-free.
pub(crate) fn mkdir_raw(dir: &CStr) -> (i32, i32) {
    // SAFETY: `dir` is a valid NUL-terminated string that outlives the
    // call; mkdir reads it and touches no other memory of ours.
    let rc = unsafe { libc::mkdir(dir.as_ptr(), DIR_CREATE_MODE) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (rc, errno)
}

/// Calls `open(dir, O_RDONLY|O_DIRECTORY|O_NOFOLLOW|O_CLOEXEC)`.
///
/// Returns `(fd, errno)`; `errno` is only meaningful when `fd` is
/// negative. Branch-free.
pub(crate) fn open_dir_raw(dir: &CStr) -> (i32, i32) {
    // SAFETY: `dir` is a valid NUL-terminated string that outlives the
    // call; open reads it and touches no other memory of ours. Without
    // O_CREAT, open takes no mode argument.
    let fd = unsafe { libc::open(dir.as_ptr(), DIR_OPEN_FLAGS) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (fd, errno)
}

/// Calls `openat(dirfd, name, O_RDWR|O_CREAT|O_NOFOLLOW|O_CLOEXEC,
/// 0600)`: opens (or creates) `name` inside the open directory.
///
/// Returns `(fd, errno)`; `errno` is only meaningful when `fd` is
/// negative. Branch-free.
pub(crate) fn openat_raw(dirfd: RawFd, name: &CStr) -> (i32, i32) {
    // SAFETY: `name` is a valid NUL-terminated string that outlives the
    // call; openat reads it and touches no other memory of ours. A bad
    // `dirfd` only makes the call fail. The mode is passed as the
    // `c_uint` that C's variadic openat expects.
    let fd = unsafe { libc::openat(dirfd, name.as_ptr(), OPEN_FLAGS, CREATE_MODE) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (fd, errno)
}

/// Takes ownership of a descriptor, so it is closed when dropped.
///
/// Branch-free: callers pass only a descriptor that [`map_open_dir`] or
/// [`map_open`] has just accepted.
fn own_fd(fd: RawFd) -> OwnedFd {
    // SAFETY: the caller passes a descriptor that `open` or `openat`
    // just returned and `map_open_dir` or `map_open` confirmed is not
    // negative; it is open and nothing else owns or closes it.
    unsafe { OwnedFd::from_raw_fd(fd) }
}

/// Calls `fstat(fd)`.
///
/// Returns `(rc, errno, st_mode, st_uid, st_nlink)`. `rc` is 0 on
/// success; the other values are only meaningful when it is.
/// Branch-free.
pub(crate) fn fstat_raw(fd: RawFd) -> (i32, i32, libc::mode_t, libc::uid_t, libc::nlink_t) {
    // SAFETY: `stat` holds only integers, so all-zero bytes are a valid
    // value.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is a live, writable `stat`, exactly what fstat
    // fills; a bad descriptor only makes the call fail.
    let rc = unsafe { libc::fstat(fd, &raw mut st) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (rc, errno, st.st_mode, st.st_uid, st.st_nlink)
}

/// Calls `flock(fd, LOCK_EX | LOCK_NB)`: try to take an exclusive lock
/// without waiting.
///
/// Returns `(rc, errno)`; `errno` is only meaningful when `rc` is not
/// 0. Branch-free.
pub(crate) fn flock_raw(fd: RawFd) -> (i32, i32) {
    // SAFETY: flock takes two plain integers and touches no memory we
    // own; a bad descriptor only makes the call fail.
    let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    (rc, errno)
}

/// Interprets the result of `mkdir`: success, or a path that already
/// exists, lets the caller go on (what is there is checked next,
/// through an open descriptor). Anything else is the reason no lock is
/// taken.
pub fn map_mkdir(rc: i32, errno: i32) -> Result<(), String> {
    if rc == 0 || (rc == -1 && errno == libc::EEXIST) {
        Ok(())
    } else if errno == libc::EACCES || errno == libc::EPERM {
        Err(NOT_ROOT_REASON.to_string())
    } else {
        Err(OsError::Errno {
            op: "create the lock directory",
            errno,
        }
        .to_string())
    }
}

/// Interprets the result of opening the lock directory: a descriptor
/// of 0 or more is success; anything else is the reason no lock is
/// taken. macOS reports a symlink opened with `O_DIRECTORY |
/// O_NOFOLLOW` as `ENOTDIR`; `ELOOP` is treated the same.
pub fn map_open_dir(fd: i32, errno: i32) -> Result<RawFd, String> {
    if fd >= 0 {
        Ok(fd)
    } else if errno == libc::ENOTDIR || errno == libc::ELOOP {
        Err(DIR_NOT_A_DIRECTORY.to_string())
    } else if errno == libc::EACCES || errno == libc::EPERM {
        Err(NOT_ROOT_REASON.to_string())
    } else {
        Err(OsError::Errno {
            op: "open the lock directory",
            errno,
        }
        .to_string())
    }
}

/// Interprets the result of `fstat` on the lock directory: only
/// `rc == 0` is success, and then the raw fields become a [`DirStat`].
pub fn map_fstat_dir(
    rc: i32,
    errno: i32,
    mode: libc::mode_t,
    uid: libc::uid_t,
) -> Result<DirStat, String> {
    if rc == 0 {
        Ok(DirStat {
            is_dir: mode & libc::S_IFMT == libc::S_IFDIR,
            uid,
            mode: u32::from(mode & PERMISSION_BITS),
        })
    } else {
        Err(OsError::Errno { op: "fstat", errno }.to_string())
    }
}

/// Checks the `fstat` result for the open lock directory: `Ok` only if
/// the call succeeded and [`classify_lock_dir`] says the directory is
/// ours.
fn check_lock_dir(
    rc: i32,
    errno: i32,
    mode: libc::mode_t,
    uid: libc::uid_t,
    owner_uid: u32,
) -> Result<(), String> {
    let st = map_fstat_dir(rc, errno, mode, uid)?;
    match classify_lock_dir(&st, owner_uid) {
        LockCheck::Ours => Ok(()),
        LockCheck::NotOurs(reason) => Err(reason.to_string()),
    }
}

/// Interprets the result of opening the lock file: a descriptor of 0
/// or more is success; anything else is the reason no lock is taken.
pub fn map_open(fd: i32, errno: i32) -> Result<RawFd, String> {
    if fd >= 0 {
        Ok(fd)
    } else if errno == libc::EACCES || errno == libc::EPERM {
        Err(NOT_ROOT_REASON.to_string())
    } else {
        Err(OsError::Errno { op: "open", errno }.to_string())
    }
}

/// Interprets the result of `fstat`: only `rc == 0` is success, and
/// then the raw fields become a [`LockStat`].
pub fn map_fstat(
    rc: i32,
    errno: i32,
    mode: libc::mode_t,
    uid: libc::uid_t,
    nlink: libc::nlink_t,
) -> Result<LockStat, String> {
    if rc == 0 {
        Ok(LockStat {
            is_regular: mode & libc::S_IFMT == libc::S_IFREG,
            uid,
            mode: u32::from(mode & PERMISSION_BITS),
            nlink: u64::from(nlink),
        })
    } else {
        Err(OsError::Errno { op: "fstat", errno }.to_string())
    }
}

/// Interprets the result of `flock` on `fd`: only `rc == 0` holds the
/// lock. On any other result `fd` is closed here.
pub fn map_flock(fd: OwnedFd, rc: i32, errno: i32) -> LockOutcome {
    if rc == 0 {
        LockOutcome::Held(fd)
    } else if errno == libc::EWOULDBLOCK {
        LockOutcome::Contended
    } else {
        LockOutcome::Unlocked(OsError::Errno { op: "flock", errno }.to_string())
    }
}

/// Checks the `fstat` result for the open lock file: `Ok` only if the
/// call succeeded and [`classify_lock`] says the file is ours.
fn check_lock_file(
    rc: i32,
    errno: i32,
    mode: libc::mode_t,
    uid: libc::uid_t,
    nlink: libc::nlink_t,
    owner_uid: u32,
) -> Result<(), String> {
    let st = map_fstat(rc, errno, mode, uid, nlink)?;
    match classify_lock(&st, owner_uid) {
        LockCheck::Ours => Ok(()),
        LockCheck::NotOurs(reason) => Err(reason.to_string()),
    }
}

/// Tries to take the single-instance lock on the file `name` inside
/// the directory `dir`. Both must belong to `owner_uid` (0 in
/// production).
///
/// The steps, each of which must clearly succeed:
///
/// 1. Create `dir` with mode 0700 if it does not exist.
/// 2. Open `dir`, refusing a symlink or anything that is not a
///    directory.
/// 3. Check through that descriptor that the directory is ours
///    ([`classify_lock_dir`]).
/// 4. Open `name` relative to that descriptor, creating it with mode
///    0600 if it does not exist, and check through the new descriptor
///    that the file is ours ([`classify_lock`]).
/// 5. Lock the file.
///
/// Nothing that already exists is ever changed or removed. Every
/// failure ends in [`LockOutcome::Unlocked`] with a reason, except a
/// lock held by someone else, which is [`LockOutcome::Contended`].
pub fn acquire_lock(dir: &str, name: &str, owner_uid: u32) -> LockOutcome {
    if !lock_name_is_plain(name) {
        return LockOutcome::Unlocked("the lock file name is not a plain file name".to_string());
    }
    let (Ok(c_dir), Ok(c_name)) = (CString::new(dir), CString::new(name)) else {
        return LockOutcome::Unlocked("the lock path contains a NUL byte".to_string());
    };

    let (rc, errno) = mkdir_raw(&c_dir);
    if let Err(reason) = map_mkdir(rc, errno) {
        return LockOutcome::Unlocked(reason);
    }
    let (raw_fd, errno) = open_dir_raw(&c_dir);
    let dir_fd = match map_open_dir(raw_fd, errno) {
        Ok(raw_fd) => own_fd(raw_fd),
        Err(reason) => return LockOutcome::Unlocked(reason),
    };
    let (rc, errno, mode, uid, _) = fstat_raw(dir_fd.as_raw_fd());
    if let Err(reason) = check_lock_dir(rc, errno, mode, uid, owner_uid) {
        return LockOutcome::Unlocked(reason);
    }

    let (raw_fd, errno) = openat_raw(dir_fd.as_raw_fd(), &c_name);
    let fd = match map_open(raw_fd, errno) {
        Ok(raw_fd) => own_fd(raw_fd),
        Err(reason) => return LockOutcome::Unlocked(reason),
    };
    let (rc, errno, mode, uid, nlink) = fstat_raw(fd.as_raw_fd());
    if let Err(reason) = check_lock_file(rc, errno, mode, uid, nlink, owner_uid) {
        return LockOutcome::Unlocked(reason);
    }
    let (rc, errno) = flock_raw(fd.as_raw_fd());
    map_flock(fd, rc, errno)
}

#[cfg(test)]
#[path = "lock_tests.rs"]
mod tests;
