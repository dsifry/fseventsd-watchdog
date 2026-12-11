use super::*;
use crate::os::signals::RealSignals;
use crate::traits::Signals;
use crate::types::Sig;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command};
use std::time::{SystemTime, UNIX_EPOCH};

/// A `/bin/sleep 30` child this test spawned; killed and reaped on drop
/// so a failing assertion never leaves it behind.
struct Sleeper(Child);

impl Sleeper {
    fn spawn() -> Sleeper {
        Sleeper(Command::new("/bin/sleep").arg("30").spawn().unwrap())
    }

    fn pid(&self) -> Pid {
        Pid::new(i64::from(self.0.id())).unwrap()
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The current wall clock in microseconds since the epoch.
fn wall_micros() -> i64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(d.as_micros()).unwrap()
}

fn errno(op: &'static str, errno: i32) -> OsError {
    OsError::Errno { op, errno }
}

const SEC: u64 = 1_765_000_000;

// ---- map_footprint ----

#[test]
fn map_footprint_success() {
    assert_eq!(map_footprint(0, 0, 7_500_000), Ok(7_500_000));
}

#[test]
fn map_footprint_success_ignores_stale_errno() {
    assert_eq!(map_footprint(0, libc::EPERM, 42), Ok(42));
}

#[test]
fn map_footprint_eperm() {
    assert_eq!(
        map_footprint(-1, libc::EPERM, 0),
        Err(errno("proc_pid_rusage", libc::EPERM))
    );
}

#[test]
fn map_footprint_error_never_returns_the_buffer_value() {
    assert_eq!(
        map_footprint(-1, libc::ESRCH, 123_456),
        Err(errno("proc_pid_rusage", libc::ESRCH))
    );
}

#[test]
fn map_footprint_unexpected_positive_rc_is_an_error() {
    assert_eq!(
        map_footprint(1, 0, 123_456),
        Err(errno("proc_pid_rusage", 0))
    );
}

// ---- map_bsdinfo ----

#[test]
fn map_bsdinfo_success() {
    let (start, uid) = map_bsdinfo(BSDINFO_SIZE, 0, SEC, 250_000, 501);
    assert_eq!(start, Ok(UtcMicros(1_765_000_000_250_000)));
    assert_eq!(uid, Ok(501));
}

#[test]
fn map_bsdinfo_success_ignores_stale_errno() {
    let (start, uid) = map_bsdinfo(BSDINFO_SIZE, libc::EPERM, SEC, 0, 0);
    assert_eq!(start, Ok(UtcMicros(1_765_000_000_000_000)));
    assert_eq!(uid, Ok(0));
}

#[test]
fn map_bsdinfo_minus_one_eperm() {
    let (start, uid) = map_bsdinfo(-1, libc::EPERM, SEC, 1, 501);
    assert_eq!(start, Err(errno("proc_pidinfo", libc::EPERM)));
    assert_eq!(uid, Err(errno("proc_pidinfo", libc::EPERM)));
}

/// The real non-root case for fseventsd: rc 0 with errno EPERM.
#[test]
fn map_bsdinfo_zero_rc_eperm() {
    let (start, uid) = map_bsdinfo(0, libc::EPERM, 0, 0, 0);
    assert_eq!(start, Err(errno("proc_pidinfo", libc::EPERM)));
    assert_eq!(uid, Err(errno("proc_pidinfo", libc::EPERM)));
}

#[test]
fn map_bsdinfo_zero_rc_never_returns_buffer_values() {
    let (start, uid) = map_bsdinfo(0, libc::ESRCH, SEC, 5, 501);
    assert_eq!(start, Err(errno("proc_pidinfo", libc::ESRCH)));
    assert_eq!(uid, Err(errno("proc_pidinfo", libc::ESRCH)));
}

#[test]
fn map_bsdinfo_short_read_is_an_error() {
    let (start, uid) = map_bsdinfo(BSDINFO_SIZE - 1, 0, SEC, 5, 501);
    assert_eq!(start, Err(errno("proc_pidinfo", 0)));
    assert_eq!(uid, Err(errno("proc_pidinfo", 0)));
}

#[test]
fn map_bsdinfo_long_read_is_an_error() {
    let (start, uid) = map_bsdinfo(BSDINFO_SIZE + 1, 0, SEC, 5, 501);
    assert_eq!(start, Err(errno("proc_pidinfo", 0)));
    assert_eq!(uid, Err(errno("proc_pidinfo", 0)));
}

#[test]
fn bsdinfo_size_is_the_struct_size() {
    assert_eq!(
        usize::try_from(BSDINFO_SIZE).unwrap(),
        std::mem::size_of::<libc::proc_bsdinfo>()
    );
}

/// Seconds too large for `i64` microseconds: the start is refused, the
/// uid (an independent field) is still reported.
#[test]
fn map_bsdinfo_seconds_overflow_refuses_start_only() {
    let (start, uid) = map_bsdinfo(BSDINFO_SIZE, 0, u64::MAX, 0, 501);
    assert!(
        matches!(
            start,
            Err(OsError::Parse {
                what: "process start time",
                ..
            })
        ),
        "{start:?}"
    );
    assert_eq!(uid, Ok(501));
}

#[test]
fn map_bsdinfo_seconds_times_million_overflow_refuses_start() {
    let sec = u64::try_from(i64::MAX).unwrap() / 1_000_000 + 1;
    let (start, _) = map_bsdinfo(BSDINFO_SIZE, 0, sec, 0, 501);
    assert!(
        matches!(
            start,
            Err(OsError::Parse {
                what: "process start time",
                ..
            })
        ),
        "{start:?}"
    );
}

#[test]
fn map_bsdinfo_microseconds_out_of_range_refuses_start() {
    let (start, uid) = map_bsdinfo(BSDINFO_SIZE, 0, SEC, 1_000_000, 501);
    assert_eq!(
        start,
        Err(OsError::Parse {
            what: "process start time",
            detail: "1765000000 s 1000000 us".to_owned()
        })
    );
    assert_eq!(uid, Ok(501));
    let (start, _) = map_bsdinfo(BSDINFO_SIZE, 0, SEC, u64::MAX, 501);
    assert!(matches!(start, Err(OsError::Parse { .. })), "{start:?}");
}

#[test]
fn map_bsdinfo_largest_microseconds_accepted() {
    let (start, _) = map_bsdinfo(BSDINFO_SIZE, 0, SEC, 999_999, 501);
    assert_eq!(start, Ok(UtcMicros(1_765_000_000_999_999)));
}

// ---- map_path ----

#[test]
fn map_path_truncates_to_rc() {
    let mut buf = b"/bin/sleep".to_vec();
    buf.resize(4096, 0);
    assert_eq!(map_path(10, 0, buf), Ok(b"/bin/sleep".to_vec()));
}

#[test]
fn map_path_success_ignores_stale_errno() {
    assert_eq!(
        map_path(2, libc::EPERM, b"/xyz".to_vec()),
        Ok(b"/x".to_vec())
    );
}

#[test]
fn map_path_rc_equal_to_buffer_length() {
    assert_eq!(map_path(4, 0, b"/bin".to_vec()), Ok(b"/bin".to_vec()));
}

#[test]
fn map_path_zero_rc_is_an_error() {
    assert_eq!(
        map_path(0, libc::ESRCH, b"/bin/sleep".to_vec()),
        Err(errno("proc_pidpath", libc::ESRCH))
    );
}

#[test]
fn map_path_negative_rc_is_an_error() {
    assert_eq!(
        map_path(-1, libc::EPERM, b"/bin/sleep".to_vec()),
        Err(errno("proc_pidpath", libc::EPERM))
    );
}

#[test]
fn map_path_rc_past_the_buffer_is_an_error() {
    assert_eq!(
        map_path(5, 0, b"/bin".to_vec()),
        Err(errno("proc_pidpath", 0))
    );
}

// ---- alive_from_kill ----

#[test]
fn alive_when_kill_succeeds() {
    assert!(alive_from_kill(0, 0));
}

#[test]
fn alive_when_kill_is_refused_with_eperm() {
    assert!(alive_from_kill(-1, libc::EPERM));
}

#[test]
fn not_alive_when_no_such_process() {
    assert!(!alive_from_kill(-1, libc::ESRCH));
}

#[test]
fn not_alive_on_any_other_errno() {
    assert!(!alive_from_kill(-1, libc::EINVAL));
    assert!(!alive_from_kill(-1, 0));
}

// ---- real targets ----

#[test]
fn own_process_snapshot() {
    let now = wall_micros();
    let own = Pid::new(i64::from(std::process::id())).unwrap();
    let snap = RealProcs.snapshot(own);

    assert!(snap.footprint.clone().unwrap() > 0, "{snap:?}");
    let start = snap.start.clone().unwrap();
    assert!(start.0 <= now, "started in the past: {start:?} vs {now}");
    assert!(start.0 > now - 3_600_000_000, "started within the hour");
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    assert_eq!(snap.uid, Ok(uid));
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    assert_eq!(snap.exe_path, Ok(exe.as_os_str().as_bytes().to_vec()));
    assert!(RealProcs.is_alive(own));
}

/// Signal 0 sends nothing; it only asks whether pid 1 may be signalled.
#[test]
fn is_alive_eperm_arm() {
    // SAFETY: geteuid has no preconditions and cannot fail.
    assert_ne!(
        unsafe { libc::geteuid() },
        0,
        "run the tests as a normal user"
    );
    let (rc, errno) = crate::os::signals::kill_raw(1, 0);
    assert_eq!((rc, errno), (-1, libc::EPERM));
    assert!(is_alive_raw(1));
}

#[test]
fn spawned_sleep_snapshot_and_term() {
    let test_start = wall_micros();
    let mut child = Sleeper::spawn();
    let pid = child.pid();

    let snap = RealProcs.snapshot(pid);
    let start = snap.start.clone().unwrap();
    assert!(
        start.0 >= test_start - 1_000_000,
        "{start:?} vs {test_start}"
    );
    assert!(start.0 <= wall_micros());
    assert!(snap.footprint.clone().unwrap() > 0, "{snap:?}");
    // SAFETY: getuid has no preconditions and cannot fail.
    assert_eq!(snap.uid, Ok(unsafe { libc::getuid() }));
    assert_eq!(snap.exe_path, Ok(b"/bin/sleep".to_vec()));
    assert!(RealProcs.is_alive(pid));

    assert_eq!(RealSignals.send(pid, Sig::Term), Ok(()));
    let status = child.0.wait().unwrap();
    assert_eq!(
        status.signal(),
        Some(15),
        "child died of SIGTERM: {status:?}"
    );
    assert!(!RealProcs.is_alive(pid), "reaped child is gone");
}

/// Every field of a gone process is its own error; nothing is defaulted.
#[test]
fn reaped_child_snapshot_is_all_errors() {
    let mut child = Sleeper::spawn();
    let pid = child.pid();
    child.0.kill().unwrap();
    child.0.wait().unwrap();

    let snap = RealProcs.snapshot(pid);
    assert_eq!(snap.footprint, Err(errno("proc_pid_rusage", libc::ESRCH)));
    assert_eq!(snap.start, Err(errno("proc_pidinfo", libc::ESRCH)));
    assert_eq!(snap.uid, Err(errno("proc_pidinfo", libc::ESRCH)));
    assert_eq!(snap.exe_path, Err(errno("proc_pidpath", libc::ESRCH)));
    assert!(!RealProcs.is_alive(pid));
}
