use super::*;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const NOT_ROOT: &str = "not running as root; the lock is skipped";
const NOT_REGULAR: &str = "the lock file is not a regular file";
const WRONG_OWNER: &str = "the lock file is not owned by the expected user";
const LOOSE_MODE: &str = "the lock file is accessible by group or others";
const LINKED: &str = "the lock file does not have exactly one hard link";

/// A unique directory under the system temp dir, removed on drop so a
/// failing assertion never leaves files behind.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("fswd-lock-{}-{n}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        TempDir(dir)
    }

    /// The path of `name` inside the directory, as the `&str` that
    /// `acquire_lock` takes.
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn my_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// Creates `path` with exactly `mode` (set explicitly, so the umask
/// does not matter).
fn create_with_mode(path: &str, mode: u32) {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn mode_of(path: &str) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn ours() -> LockStat {
    LockStat {
        is_regular: true,
        uid: 0,
        mode: 0o600,
        nlink: 1,
    }
}

fn dev_null() -> OwnedFd {
    OwnedFd::from(fs::File::open("/dev/null").unwrap())
}

fn unlocked_reason(outcome: LockOutcome) -> String {
    match outcome {
        LockOutcome::Unlocked(reason) => reason,
        other => panic!("expected Unlocked, got {other:?}"),
    }
}

// ---- classify_lock ----

#[test]
fn classify_ours() {
    assert_eq!(classify_lock(&ours(), 0), LockCheck::Ours);
}

#[test]
fn classify_owner_only_modes_are_ours() {
    for mode in [0o600, 0o400, 0o200, 0o000, 0o700] {
        let st = LockStat { mode, ..ours() };
        assert_eq!(classify_lock(&st, 0), LockCheck::Ours, "mode {mode:o}");
    }
}

#[test]
fn classify_any_group_bit_is_not_ours() {
    for mode in [0o640, 0o620, 0o610, 0o660] {
        let st = LockStat { mode, ..ours() };
        assert_eq!(
            classify_lock(&st, 0),
            LockCheck::NotOurs(LOOSE_MODE),
            "mode {mode:o}"
        );
    }
}

#[test]
fn classify_any_other_bit_is_not_ours() {
    for mode in [0o604, 0o602, 0o601, 0o644, 0o666] {
        let st = LockStat { mode, ..ours() };
        assert_eq!(
            classify_lock(&st, 0),
            LockCheck::NotOurs(LOOSE_MODE),
            "mode {mode:o}"
        );
    }
}

#[test]
fn classify_wrong_uid_is_not_ours() {
    let st = LockStat { uid: 501, ..ours() };
    assert_eq!(classify_lock(&st, 0), LockCheck::NotOurs(WRONG_OWNER));
}

#[test]
fn classify_root_file_is_not_ours_for_another_owner() {
    assert_eq!(classify_lock(&ours(), 501), LockCheck::NotOurs(WRONG_OWNER));
}

#[test]
fn classify_two_links_is_not_ours() {
    let st = LockStat { nlink: 2, ..ours() };
    assert_eq!(classify_lock(&st, 0), LockCheck::NotOurs(LINKED));
}

#[test]
fn classify_zero_links_is_not_ours() {
    // An already-unlinked file: nobody else could ever open it, so a
    // lock on it would exclude no one.
    let st = LockStat { nlink: 0, ..ours() };
    assert_eq!(classify_lock(&st, 0), LockCheck::NotOurs(LINKED));
}

#[test]
fn classify_directory_is_not_ours() {
    let st = LockStat {
        is_regular: false,
        mode: 0o700,
        ..ours()
    };
    assert_eq!(classify_lock(&st, 0), LockCheck::NotOurs(NOT_REGULAR));
}

// ---- map_open ----

#[test]
fn map_open_success_returns_the_descriptor() {
    assert_eq!(map_open(5, 0), Ok(5));
}

#[test]
fn map_open_success_ignores_stale_errno() {
    assert_eq!(map_open(0, libc::EACCES), Ok(0));
}

#[test]
fn map_open_eacces_is_the_not_root_hint() {
    assert_eq!(map_open(-1, libc::EACCES), Err(NOT_ROOT.to_string()));
}

#[test]
fn map_open_eperm_is_the_not_root_hint() {
    assert_eq!(map_open(-1, libc::EPERM), Err(NOT_ROOT.to_string()));
}

#[test]
fn map_open_other_errno_is_reported() {
    assert_eq!(
        map_open(-1, libc::ELOOP),
        Err(format!("open failed: errno {}", libc::ELOOP))
    );
}

#[test]
fn map_open_any_negative_descriptor_is_an_error() {
    assert_eq!(map_open(-2, 0), Err("open failed: errno 0".to_string()));
}

// ---- map_fstat ----

#[test]
fn map_fstat_regular_file() {
    assert_eq!(
        map_fstat(0, 0, libc::S_IFREG | 0o600, 501, 1),
        Ok(LockStat {
            is_regular: true,
            uid: 501,
            mode: 0o600,
            nlink: 1
        })
    );
}

#[test]
fn map_fstat_success_ignores_stale_errno() {
    assert!(map_fstat(0, libc::EBADF, libc::S_IFREG | 0o600, 0, 1).is_ok());
}

#[test]
fn map_fstat_directory_is_not_regular() {
    assert_eq!(
        map_fstat(0, 0, libc::S_IFDIR | 0o755, 0, 2),
        Ok(LockStat {
            is_regular: false,
            uid: 0,
            mode: 0o755,
            nlink: 2
        })
    );
}

#[test]
fn map_fstat_other_file_types_are_not_regular() {
    for kind in [libc::S_IFIFO, libc::S_IFLNK, libc::S_IFCHR, libc::S_IFSOCK] {
        let st = map_fstat(0, 0, kind | 0o600, 0, 1).unwrap();
        assert!(!st.is_regular, "type {kind:o}");
    }
}

#[test]
fn map_fstat_keeps_all_permission_bits() {
    let st = map_fstat(0, 0, libc::S_IFREG | 0o7644, 0, 1).unwrap();
    assert_eq!(st.mode, 0o7644);
}

#[test]
fn map_fstat_error_is_reported() {
    assert_eq!(
        map_fstat(-1, libc::EBADF, 0, 0, 0),
        Err(format!("fstat failed: errno {}", libc::EBADF))
    );
}

#[test]
fn map_fstat_unexpected_positive_rc_is_an_error() {
    assert_eq!(
        map_fstat(1, 0, libc::S_IFREG | 0o600, 0, 1),
        Err("fstat failed: errno 0".to_string())
    );
}

// ---- check_lock_file ----

#[test]
fn check_lock_file_accepts_our_file() {
    assert_eq!(
        check_lock_file(0, 0, libc::S_IFREG | 0o600, 0, 1, 0),
        Ok(())
    );
}

#[test]
fn check_lock_file_fstat_error_is_refused() {
    // Values that would otherwise pass: a failed fstat must never be
    // read as "the file is ours".
    assert_eq!(
        check_lock_file(-1, libc::EIO, libc::S_IFREG | 0o600, 0, 1, 0),
        Err(format!("fstat failed: errno {}", libc::EIO))
    );
}

#[test]
fn check_lock_file_not_ours_carries_the_reason() {
    assert_eq!(
        check_lock_file(0, 0, libc::S_IFREG | 0o644, 0, 1, 0),
        Err(LOOSE_MODE.to_string())
    );
    assert_eq!(
        check_lock_file(0, 0, libc::S_IFREG | 0o600, 501, 1, 0),
        Err(WRONG_OWNER.to_string())
    );
    assert_eq!(
        check_lock_file(0, 0, libc::S_IFREG | 0o600, 0, 2, 0),
        Err(LINKED.to_string())
    );
    assert_eq!(
        check_lock_file(0, 0, libc::S_IFIFO | 0o600, 0, 1, 0),
        Err(NOT_REGULAR.to_string())
    );
}

// ---- map_flock ----

#[test]
fn map_flock_success_holds_the_descriptor() {
    let fd = dev_null();
    let raw = fd.as_raw_fd();
    match map_flock(fd, 0, 0) {
        LockOutcome::Held(held) => assert_eq!(held.as_raw_fd(), raw),
        other => panic!("expected Held, got {other:?}"),
    }
}

#[test]
fn map_flock_success_ignores_stale_errno() {
    assert!(matches!(
        map_flock(dev_null(), 0, libc::EWOULDBLOCK),
        LockOutcome::Held(_)
    ));
}

#[test]
fn map_flock_ewouldblock_is_contended() {
    assert!(matches!(
        map_flock(dev_null(), -1, libc::EWOULDBLOCK),
        LockOutcome::Contended
    ));
}

#[test]
fn map_flock_other_errno_is_unlocked() {
    assert_eq!(
        unlocked_reason(map_flock(dev_null(), -1, libc::ENOLCK)),
        format!("flock failed: errno {}", libc::ENOLCK)
    );
}

#[test]
fn map_flock_unexpected_positive_rc_is_unlocked() {
    assert_eq!(
        unlocked_reason(map_flock(dev_null(), 1, 0)),
        "flock failed: errno 0"
    );
}

// ---- acquire_lock against real files ----

#[test]
fn first_acquire_holds() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    let outcome = acquire_lock(&path, my_uid());
    assert!(matches!(outcome, LockOutcome::Held(_)), "{outcome:?}");
}

#[test]
fn acquire_creates_the_file_owner_only() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    let _held = acquire_lock(&path, my_uid());
    assert_eq!(mode_of(&path), 0o600);
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
}

#[test]
fn held_descriptor_is_close_on_exec() {
    let dir = TempDir::new();
    let LockOutcome::Held(fd) = acquire_lock(&dir.path("lock"), my_uid()) else {
        panic!("expected Held");
    };
    // SAFETY: F_GETFD only reads the flags of a descriptor we own.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
    assert!(flags >= 0);
    assert_ne!(flags & libc::FD_CLOEXEC, 0);
}

#[test]
fn second_acquire_is_contended() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    let first = acquire_lock(&path, my_uid());
    assert!(matches!(first, LockOutcome::Held(_)), "{first:?}");
    let second = acquire_lock(&path, my_uid());
    assert!(matches!(second, LockOutcome::Contended), "{second:?}");
    // The failed attempt must not have released the first lock.
    let third = acquire_lock(&path, my_uid());
    assert!(matches!(third, LockOutcome::Contended), "{third:?}");
}

#[test]
fn released_on_drop() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    let first = acquire_lock(&path, my_uid());
    assert!(matches!(first, LockOutcome::Held(_)), "{first:?}");
    drop(first);
    let again = acquire_lock(&path, my_uid());
    assert!(matches!(again, LockOutcome::Held(_)), "{again:?}");
}

#[test]
fn existing_owner_only_file_is_reused() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    create_with_mode(&path, 0o600);
    let outcome = acquire_lock(&path, my_uid());
    assert!(matches!(outcome, LockOutcome::Held(_)), "{outcome:?}");
}

#[test]
fn loose_mode_is_unlocked_not_chmodded() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    create_with_mode(&path, 0o644);
    assert_eq!(unlocked_reason(acquire_lock(&path, my_uid())), LOOSE_MODE);
    assert_eq!(mode_of(&path), 0o644);
}

#[test]
fn loose_mode_file_is_not_locked() {
    // A refused file must not be left locked: whoever planted it could
    // otherwise see (or rely on) a lock held on their file.
    let dir = TempDir::new();
    let path = dir.path("lock");
    create_with_mode(&path, 0o644);
    let _refused = acquire_lock(&path, my_uid());
    let probe = fs::File::open(&path).unwrap();
    // SAFETY: flock on a descriptor this test owns.
    let rc = unsafe { libc::flock(probe.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(rc, 0);
}

#[test]
fn wrong_owner_is_unlocked() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    create_with_mode(&path, 0o600);
    let not_me = my_uid().wrapping_add(1);
    assert_eq!(unlocked_reason(acquire_lock(&path, not_me)), WRONG_OWNER);
}

#[test]
fn hard_link_is_unlocked() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    let other = dir.path("other-name");
    create_with_mode(&other, 0o600);
    fs::hard_link(&other, &path).unwrap();
    assert_eq!(unlocked_reason(acquire_lock(&path, my_uid())), LINKED);
    assert_eq!(mode_of(&other), 0o600);
    assert_eq!(fs::metadata(&other).unwrap().nlink(), 2);
}

#[test]
fn symlink_is_unlocked() {
    // The target would pass every fstat check, so only O_NOFOLLOW
    // stands between the symlink and a held lock.
    let dir = TempDir::new();
    let path = dir.path("lock");
    let target = dir.path("target");
    create_with_mode(&target, 0o600);
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&path, my_uid())),
        format!("open failed: errno {}", libc::ELOOP)
    );
}

#[test]
fn dangling_symlink_is_unlocked_and_target_not_created() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    let target = dir.path("target");
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(matches!(
        acquire_lock(&path, my_uid()),
        LockOutcome::Unlocked(_)
    ));
    assert!(!Path::new(&target).exists());
}

#[test]
fn fifo_is_unlocked() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    let c_path = CString::new(path.clone()).unwrap();
    // SAFETY: the path is a valid NUL-terminated string that outlives
    // the call; mkfifo only creates a directory entry.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    assert_eq!(unlocked_reason(acquire_lock(&path, my_uid())), NOT_REGULAR);
}

#[test]
fn directory_is_unlocked() {
    let dir = TempDir::new();
    let path = dir.path("lock");
    fs::create_dir(&path).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&path, my_uid())),
        format!("open failed: errno {}", libc::EISDIR)
    );
}

#[test]
fn nul_in_path_is_unlocked() {
    assert_eq!(
        unlocked_reason(acquire_lock("/tmp/fswd\0lock", my_uid())),
        "the lock path contains a NUL byte"
    );
}

#[test]
fn unwritable_dir_is_not_root_hint() {
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    assert_ne!(euid, 0, "this test must not run as root");
    let path = format!("/var/run/fswd-test-{}.lock", std::process::id());
    assert_eq!(unlocked_reason(acquire_lock(&path, euid)), NOT_ROOT);
    assert!(!Path::new(&path).exists());
}
