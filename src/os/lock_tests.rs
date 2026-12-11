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
const DIR_NOT_DIR: &str = "the lock directory is a symlink or not a directory";
const DIR_WRONG_OWNER: &str = "the lock directory is not owned by the expected user";
const DIR_LOOSE_MODE: &str = "the lock directory is accessible by group or others";
const BAD_NAME: &str = "the lock file name is not a plain file name";

/// The lock file's name inside the lock directory in these tests.
const NAME: &str = "lock";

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

    /// The path of `name` inside the directory, as a `String` whose
    /// `&str` is what `acquire_lock` takes.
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

/// Creates the directory `path` with exactly `mode`.
fn create_dir_with_mode(path: &str, mode: u32) {
    fs::create_dir(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A lock directory (mode 0700) inside `dir`, and the path of the lock
/// file inside it.
fn lock_dir_in(dir: &TempDir) -> (String, String) {
    let lock_dir = dir.path("lockdir");
    create_dir_with_mode(&lock_dir, 0o700);
    let file = format!("{lock_dir}/{NAME}");
    (lock_dir, file)
}

fn our_dir() -> DirStat {
    DirStat {
        is_dir: true,
        uid: 0,
        mode: 0o700,
    }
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

// ---- classify_lock_dir ----

#[test]
fn classify_dir_ours() {
    assert_eq!(classify_lock_dir(&our_dir(), 0), LockCheck::Ours);
}

#[test]
fn classify_dir_owner_only_modes_are_ours() {
    for mode in [0o700, 0o500, 0o300, 0o000] {
        let st = DirStat { mode, ..our_dir() };
        assert_eq!(classify_lock_dir(&st, 0), LockCheck::Ours, "mode {mode:o}");
    }
}

#[test]
fn classify_dir_any_group_bit_is_not_ours() {
    for mode in [0o740, 0o720, 0o710, 0o750, 0o770] {
        let st = DirStat { mode, ..our_dir() };
        assert_eq!(
            classify_lock_dir(&st, 0),
            LockCheck::NotOurs(DIR_LOOSE_MODE),
            "mode {mode:o}"
        );
    }
}

#[test]
fn classify_dir_any_other_bit_is_not_ours() {
    for mode in [0o704, 0o702, 0o701, 0o755, 0o777, 0o1777] {
        let st = DirStat { mode, ..our_dir() };
        assert_eq!(
            classify_lock_dir(&st, 0),
            LockCheck::NotOurs(DIR_LOOSE_MODE),
            "mode {mode:o}"
        );
    }
}

#[test]
fn classify_dir_wrong_uid_is_not_ours() {
    let st = DirStat {
        uid: 501,
        ..our_dir()
    };
    assert_eq!(
        classify_lock_dir(&st, 0),
        LockCheck::NotOurs(DIR_WRONG_OWNER)
    );
}

#[test]
fn classify_dir_root_dir_is_not_ours_for_another_owner() {
    assert_eq!(
        classify_lock_dir(&our_dir(), 501),
        LockCheck::NotOurs(DIR_WRONG_OWNER)
    );
}

#[test]
fn classify_dir_non_directory_is_not_ours() {
    let st = DirStat {
        is_dir: false,
        ..our_dir()
    };
    assert_eq!(classify_lock_dir(&st, 0), LockCheck::NotOurs(DIR_NOT_DIR));
}

// ---- map_mkdir ----

#[test]
fn map_mkdir_success() {
    assert_eq!(map_mkdir(0, 0), Ok(()));
}

#[test]
fn map_mkdir_success_ignores_stale_errno() {
    assert_eq!(map_mkdir(0, libc::EACCES), Ok(()));
}

#[test]
fn map_mkdir_already_there_continues() {
    // Whatever is there is checked next, through an open descriptor.
    assert_eq!(map_mkdir(-1, libc::EEXIST), Ok(()));
}

#[test]
fn map_mkdir_eacces_is_the_not_root_hint() {
    assert_eq!(map_mkdir(-1, libc::EACCES), Err(NOT_ROOT.to_string()));
}

#[test]
fn map_mkdir_eperm_is_the_not_root_hint() {
    assert_eq!(map_mkdir(-1, libc::EPERM), Err(NOT_ROOT.to_string()));
}

#[test]
fn map_mkdir_other_errno_is_reported() {
    for errno in [libc::ENOENT, libc::EROFS, libc::ENOSPC, libc::ELOOP] {
        assert_eq!(
            map_mkdir(-1, errno),
            Err(format!("create the lock directory failed: errno {errno}"))
        );
    }
}

#[test]
fn map_mkdir_unexpected_rc_is_an_error() {
    assert_eq!(
        map_mkdir(1, 0),
        Err("create the lock directory failed: errno 0".to_string())
    );
}

// ---- map_open_dir ----

#[test]
fn map_open_dir_success_returns_the_descriptor() {
    assert_eq!(map_open_dir(7, 0), Ok(7));
    assert_eq!(map_open_dir(0, libc::ENOTDIR), Ok(0));
}

#[test]
fn map_open_dir_not_a_directory_or_symlink_is_refused() {
    // macOS reports a symlink opened with O_DIRECTORY | O_NOFOLLOW as
    // ENOTDIR; ELOOP is what O_NOFOLLOW alone gives.
    for errno in [libc::ENOTDIR, libc::ELOOP] {
        assert_eq!(map_open_dir(-1, errno), Err(DIR_NOT_DIR.to_string()));
    }
}

#[test]
fn map_open_dir_permission_errors_are_the_not_root_hint() {
    for errno in [libc::EACCES, libc::EPERM] {
        assert_eq!(map_open_dir(-1, errno), Err(NOT_ROOT.to_string()));
    }
}

#[test]
fn map_open_dir_other_errno_is_reported() {
    assert_eq!(
        map_open_dir(-1, libc::ENOENT),
        Err(format!(
            "open the lock directory failed: errno {}",
            libc::ENOENT
        ))
    );
    assert_eq!(
        map_open_dir(-2, 0),
        Err("open the lock directory failed: errno 0".to_string())
    );
}

// ---- map_fstat_dir and check_lock_dir ----

#[test]
fn map_fstat_dir_directory() {
    assert_eq!(
        map_fstat_dir(0, 0, libc::S_IFDIR | 0o700, 501),
        Ok(DirStat {
            is_dir: true,
            uid: 501,
            mode: 0o700
        })
    );
}

#[test]
fn map_fstat_dir_other_file_types_are_not_directories() {
    for kind in [
        libc::S_IFREG,
        libc::S_IFIFO,
        libc::S_IFLNK,
        libc::S_IFCHR,
        libc::S_IFSOCK,
    ] {
        let st = map_fstat_dir(0, 0, kind | 0o700, 0).unwrap();
        assert!(!st.is_dir, "type {kind:o}");
    }
}

#[test]
fn map_fstat_dir_keeps_all_permission_bits() {
    let st = map_fstat_dir(0, libc::EBADF, libc::S_IFDIR | 0o1755, 0).unwrap();
    assert_eq!(st.mode, 0o1755);
}

#[test]
fn map_fstat_dir_error_is_reported() {
    assert_eq!(
        map_fstat_dir(-1, libc::EBADF, libc::S_IFDIR | 0o700, 0),
        Err(format!("fstat failed: errno {}", libc::EBADF))
    );
    assert_eq!(
        map_fstat_dir(1, 0, libc::S_IFDIR | 0o700, 0),
        Err("fstat failed: errno 0".to_string())
    );
}

#[test]
fn check_lock_dir_accepts_our_directory() {
    assert_eq!(check_lock_dir(0, 0, libc::S_IFDIR | 0o700, 0, 0), Ok(()));
}

#[test]
fn check_lock_dir_fstat_error_is_refused() {
    // Values that would otherwise pass: a failed fstat must never be
    // read as "the directory is ours".
    assert_eq!(
        check_lock_dir(-1, libc::EIO, libc::S_IFDIR | 0o700, 0, 0),
        Err(format!("fstat failed: errno {}", libc::EIO))
    );
}

#[test]
fn check_lock_dir_not_ours_carries_the_reason() {
    assert_eq!(
        check_lock_dir(0, 0, libc::S_IFDIR | 0o755, 0, 0),
        Err(DIR_LOOSE_MODE.to_string())
    );
    assert_eq!(
        check_lock_dir(0, 0, libc::S_IFDIR | 0o700, 501, 0),
        Err(DIR_WRONG_OWNER.to_string())
    );
    assert_eq!(
        check_lock_dir(0, 0, libc::S_IFREG | 0o700, 0, 0),
        Err(DIR_NOT_DIR.to_string())
    );
}

// ---- lock_name_is_plain ----

#[test]
fn plain_names_are_accepted() {
    for name in ["lock", "a", "fseventsd-watchdog.lock", ".hidden", "..."] {
        assert!(lock_name_is_plain(name), "{name}");
    }
}

#[test]
fn names_that_could_leave_the_directory_are_refused() {
    for name in ["", ".", "..", "a/b", "/lock", "../lock", "lock/", "/"] {
        assert!(!lock_name_is_plain(name), "{name:?}");
    }
}

// ---- acquire_lock against real files ----

#[test]
fn first_acquire_holds() {
    let dir = TempDir::new();
    let outcome = acquire_lock(&dir.path("lockdir"), NAME, my_uid());
    assert!(matches!(outcome, LockOutcome::Held(_)), "{outcome:?}");
}

#[test]
fn acquire_creates_the_directory_owner_only() {
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    let _held = acquire_lock(&lock_dir, NAME, my_uid());
    let meta = fs::symlink_metadata(&lock_dir).unwrap();
    assert!(meta.is_dir());
    assert_eq!(meta.permissions().mode() & 0o7777, 0o700);
    assert_eq!(meta.uid(), my_uid());
}

#[test]
fn acquire_creates_the_file_owner_only_inside_the_directory() {
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    let _held = acquire_lock(&lock_dir, NAME, my_uid());
    let file = format!("{lock_dir}/{NAME}");
    assert_eq!(mode_of(&file), 0o600);
    assert_eq!(fs::metadata(&file).unwrap().len(), 0);
    // Nothing else was created, in the directory or next to it.
    assert_eq!(fs::read_dir(&lock_dir).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn existing_owner_only_directory_is_reused() {
    let dir = TempDir::new();
    let (lock_dir, _) = lock_dir_in(&dir);
    let outcome = acquire_lock(&lock_dir, NAME, my_uid());
    assert!(matches!(outcome, LockOutcome::Held(_)), "{outcome:?}");
    assert_eq!(mode_of(&lock_dir), 0o700);
}

#[test]
fn loose_directory_is_unlocked_not_chmodded() {
    for mode in [0o755, 0o750, 0o701, 0o1777] {
        let dir = TempDir::new();
        let lock_dir = dir.path("lockdir");
        create_dir_with_mode(&lock_dir, mode);
        assert_eq!(
            unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
            DIR_LOOSE_MODE,
            "mode {mode:o}"
        );
        // Looked at only: same mode, and no lock file was put in it.
        assert_eq!(mode_of(&lock_dir), mode);
        assert_eq!(fs::read_dir(&lock_dir).unwrap().count(), 0);
    }
}

#[test]
fn loose_directory_with_a_good_lock_file_is_still_unlocked() {
    // The file alone would pass every check; the directory decides.
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    create_with_mode(&file, 0o600);
    fs::set_permissions(&lock_dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        DIR_LOOSE_MODE
    );
}

#[test]
fn directory_of_another_owner_is_unlocked() {
    let dir = TempDir::new();
    let (lock_dir, _) = lock_dir_in(&dir);
    let not_me = my_uid().wrapping_add(1);
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, not_me)),
        DIR_WRONG_OWNER
    );
    assert_eq!(fs::read_dir(&lock_dir).unwrap().count(), 0);
}

#[test]
fn symlink_at_the_directory_is_unlocked() {
    // The target would pass every check, so only O_NOFOLLOW stands
    // between the symlink and a lock taken somewhere else.
    let dir = TempDir::new();
    let target = dir.path("target");
    create_dir_with_mode(&target, 0o700);
    let lock_dir = dir.path("lockdir");
    std::os::unix::fs::symlink(&target, &lock_dir).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        DIR_NOT_DIR
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    assert!(fs::symlink_metadata(&lock_dir).unwrap().is_symlink());
}

#[test]
fn dangling_symlink_at_the_directory_is_unlocked_and_target_not_created() {
    let dir = TempDir::new();
    let target = dir.path("target");
    let lock_dir = dir.path("lockdir");
    std::os::unix::fs::symlink(&target, &lock_dir).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        DIR_NOT_DIR
    );
    assert!(!Path::new(&target).exists());
}

#[test]
fn regular_file_at_the_directory_is_unlocked() {
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    create_with_mode(&lock_dir, 0o600);
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        DIR_NOT_DIR
    );
    assert_eq!(mode_of(&lock_dir), 0o600);
    assert!(fs::metadata(&lock_dir).unwrap().is_file());
}

#[test]
fn fifo_at_the_directory_is_unlocked_without_waiting() {
    // Without O_DIRECTORY, opening a FIFO read-only waits for a writer:
    // a planted FIFO would hang the daemon at start. (The test keeps
    // its own descriptor on the FIFO open, so that a regression shows
    // as a failed assertion in `directory_open_flags`, not as a hang
    // here.)
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    let c_path = CString::new(lock_dir.clone()).unwrap();
    // SAFETY: the path is a valid NUL-terminated string that outlives
    // the call; mkfifo only creates a directory entry.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o700) }, 0);
    let _keep_open = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&lock_dir)
        .unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        DIR_NOT_DIR
    );
}

#[test]
fn directory_open_flags() {
    // Each flag is a defence: O_DIRECTORY refuses a FIFO or device
    // without opening it, O_NOFOLLOW refuses a symlink, O_CLOEXEC keeps
    // the descriptor from child processes, and read-only is all the
    // checks need.
    assert_eq!(
        DIR_OPEN_FLAGS,
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC
    );
    assert_eq!(DIR_CREATE_MODE, 0o700);
}

#[test]
fn missing_parent_is_unlocked() {
    let dir = TempDir::new();
    let lock_dir = dir.path("no-such-parent/lockdir");
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        format!("create the lock directory failed: errno {}", libc::ENOENT)
    );
    assert!(!Path::new(&dir.path("no-such-parent")).exists());
}

#[test]
fn held_descriptor_is_close_on_exec() {
    let dir = TempDir::new();
    let LockOutcome::Held(fd) = acquire_lock(&dir.path("lockdir"), NAME, my_uid()) else {
        panic!("expected Held");
    };
    // SAFETY: F_GETFD only reads the flags of a descriptor we own.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
    assert!(flags >= 0);
    assert_ne!(flags & libc::FD_CLOEXEC, 0);
}

#[test]
fn held_descriptor_is_the_lock_file_not_the_directory() {
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    let LockOutcome::Held(fd) = acquire_lock(&lock_dir, NAME, my_uid()) else {
        panic!("expected Held");
    };
    let held = fs::File::from(fd).metadata().unwrap();
    let file = fs::metadata(format!("{lock_dir}/{NAME}")).unwrap();
    assert!(held.is_file());
    assert_eq!((held.dev(), held.ino()), (file.dev(), file.ino()));
}

#[test]
fn second_acquire_is_contended() {
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    let first = acquire_lock(&lock_dir, NAME, my_uid());
    assert!(matches!(first, LockOutcome::Held(_)), "{first:?}");
    let second = acquire_lock(&lock_dir, NAME, my_uid());
    assert!(matches!(second, LockOutcome::Contended), "{second:?}");
    // The failed attempt must not have released the first lock.
    let third = acquire_lock(&lock_dir, NAME, my_uid());
    assert!(matches!(third, LockOutcome::Contended), "{third:?}");
}

#[test]
fn released_on_drop() {
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    let first = acquire_lock(&lock_dir, NAME, my_uid());
    assert!(matches!(first, LockOutcome::Held(_)), "{first:?}");
    drop(first);
    let again = acquire_lock(&lock_dir, NAME, my_uid());
    assert!(matches!(again, LockOutcome::Held(_)), "{again:?}");
}

#[test]
fn existing_owner_only_file_is_reused() {
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    create_with_mode(&file, 0o600);
    let outcome = acquire_lock(&lock_dir, NAME, my_uid());
    assert!(matches!(outcome, LockOutcome::Held(_)), "{outcome:?}");
}

#[test]
fn loose_mode_is_unlocked_not_chmodded() {
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    create_with_mode(&file, 0o644);
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        LOOSE_MODE
    );
    assert_eq!(mode_of(&file), 0o644);
}

#[test]
fn loose_mode_file_is_not_locked() {
    // A refused file must not be left locked: whoever planted it could
    // otherwise see (or rely on) a lock held on their file.
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    create_with_mode(&file, 0o644);
    let _refused = acquire_lock(&lock_dir, NAME, my_uid());
    let probe = fs::File::open(&file).unwrap();
    // SAFETY: flock on a descriptor this test owns.
    let rc = unsafe { libc::flock(probe.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(rc, 0);
}

#[test]
fn hard_link_inside_the_directory_is_unlocked() {
    // The directory keeps other users from making the link; if one is
    // there anyway, the link count check still refuses it.
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    let other = dir.path("other-name");
    create_with_mode(&other, 0o600);
    fs::hard_link(&other, &file).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        LINKED
    );
    assert_eq!(mode_of(&other), 0o600);
    assert_eq!(fs::metadata(&other).unwrap().nlink(), 2);
}

#[test]
fn hard_link_to_the_lock_file_from_outside_is_unlocked() {
    // The attack the directory exists to stop, made by the one user who
    // can still reach the file (its owner).
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    create_with_mode(&file, 0o600);
    fs::hard_link(&file, dir.path("outside-name")).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        LINKED
    );
}

#[test]
fn symlink_at_the_file_is_unlocked() {
    // The target would pass every fstat check, so only O_NOFOLLOW
    // stands between the symlink and a held lock.
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    let target = dir.path("target");
    create_with_mode(&target, 0o600);
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        format!("open failed: errno {}", libc::ELOOP)
    );
}

#[test]
fn dangling_symlink_at_the_file_is_unlocked_and_target_not_created() {
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    let target = dir.path("target");
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert!(matches!(
        acquire_lock(&lock_dir, NAME, my_uid()),
        LockOutcome::Unlocked(_)
    ));
    assert!(!Path::new(&target).exists());
}

#[test]
fn fifo_is_unlocked() {
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    let c_path = CString::new(file).unwrap();
    // SAFETY: the path is a valid NUL-terminated string that outlives
    // the call; mkfifo only creates a directory entry.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        NOT_REGULAR
    );
}

#[test]
fn directory_at_the_file_is_unlocked() {
    let dir = TempDir::new();
    let (lock_dir, file) = lock_dir_in(&dir);
    fs::create_dir(&file).unwrap();
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, my_uid())),
        format!("open failed: errno {}", libc::EISDIR)
    );
}

#[test]
fn name_that_would_leave_the_directory_is_unlocked() {
    // `openat` resolves `../x` and absolute names outside the checked
    // directory, so such a name is refused before anything is opened.
    let dir = TempDir::new();
    let (lock_dir, _) = lock_dir_in(&dir);
    let absolute = dir.path("absolute");
    for name in ["../escaped", absolute.as_str(), "", ".", ".."] {
        assert_eq!(
            unlocked_reason(acquire_lock(&lock_dir, name, my_uid())),
            BAD_NAME,
            "{name:?}"
        );
    }
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&lock_dir).unwrap().count(), 0);
}

#[test]
fn bad_name_is_refused_before_the_directory_is_created() {
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, "a/b", my_uid())),
        BAD_NAME
    );
    assert!(!Path::new(&lock_dir).exists());
}

#[test]
fn nul_in_directory_is_unlocked() {
    assert_eq!(
        unlocked_reason(acquire_lock("/tmp/fswd\0lock", NAME, my_uid())),
        "the lock path contains a NUL byte"
    );
}

#[test]
fn nul_in_name_is_unlocked() {
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, "lo\0ck", my_uid())),
        "the lock path contains a NUL byte"
    );
    assert!(!Path::new(&lock_dir).exists());
}

#[test]
fn unwritable_parent_is_not_root_hint() {
    // What a copy started without root meets in production: it may not
    // create the directory. (Root is allowed everywhere, so this test
    // means nothing as root.)
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    assert_ne!(euid, 0, "this test must not run as root");
    let dir = TempDir::new();
    let parent = dir.path("parent");
    create_dir_with_mode(&parent, 0o500);
    let lock_dir = format!("{parent}/lockdir");
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, euid)),
        NOT_ROOT
    );
    assert!(!Path::new(&lock_dir).exists());
}

#[test]
fn unreadable_existing_directory_is_not_root_hint() {
    // What a copy started without root meets once root has created the
    // directory: it exists, and it may not be opened.
    // SAFETY: geteuid has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    assert_ne!(euid, 0, "this test must not run as root");
    let dir = TempDir::new();
    let lock_dir = dir.path("lockdir");
    create_dir_with_mode(&lock_dir, 0o000);
    assert_eq!(
        unlocked_reason(acquire_lock(&lock_dir, NAME, euid)),
        NOT_ROOT
    );
    assert_eq!(mode_of(&lock_dir), 0o000);
}
