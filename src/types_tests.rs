use super::*;

#[test]
fn pid_rejects_0_1_negative_and_overflow() {
    assert_eq!(Pid::new(0), None);
    assert_eq!(Pid::new(1), None);
    assert_eq!(Pid::new(-1), None);
    assert_eq!(Pid::new(i64::from(i32::MAX) + 1), None);
    assert_eq!(Pid::new(2).unwrap().get(), 2);
    assert_eq!(
        Pid::new(i64::from(i32::MAX)).unwrap().get(),
        i32::MAX as u32
    );
}

#[test]
fn pid_displays_as_number() {
    assert_eq!(Pid::new(1234).unwrap().to_string(), "1234");
}

#[test]
fn secs_floors_negative() {
    assert_eq!(UtcMicros(-1).secs(), -1);
    assert_eq!(UtcMicros(1_999_999).secs(), 1);
    assert_eq!(UtcMicros(0).secs(), 0);
}

#[test]
fn utc_micros_orders_by_value() {
    assert!(UtcMicros(1) < UtcMicros(2));
}

#[test]
fn target_compares_by_pid_and_start() {
    let pid = Pid::new(10).unwrap();
    let a = Target {
        pid,
        start: UtcMicros(5),
    };
    assert_eq!(
        a,
        Target {
            pid,
            start: UtcMicros(5)
        }
    );
    assert_ne!(
        a,
        Target {
            pid,
            start: UtcMicros(6)
        }
    );
}

#[test]
fn sig_variants_differ() {
    assert_ne!(Sig::Term, Sig::Kill);
}

#[test]
fn hints() {
    let errno = |errno| OsError::Errno { op: "kill", errno };
    let root_hint = Some(
        "the watchdog must run as root: run it with sudo, or reinstall it from https://dsifry.github.io/fseventsd-watchdog/",
    );
    assert_eq!(errno(1).hint(), root_hint);
    assert_eq!(errno(13).hint(), root_hint);
    assert_eq!(errno(3).hint(), None);
    assert_eq!(
        OsError::Timeout { cmd: "log" }.hint(),
        Some("the system may be overloaded; it will retry")
    );
    assert_eq!(
        OsError::Spawn {
            cmd: "log",
            errno: 2
        }
        .hint(),
        None
    );
    assert_eq!(OsError::OutputCapped { cmd: "log" }.hint(), None);
    let exit = OsError::Exit {
        cmd: "log",
        code: 1,
        stderr: String::new(),
    };
    assert_eq!(exit.hint(), None);
    let parse = OsError::Parse {
        what: "pid",
        detail: "x".into(),
    };
    assert_eq!(parse.hint(), None);
}

#[test]
fn display_names_op_and_errno() {
    let errno = OsError::Errno {
        op: "kill",
        errno: 1,
    };
    assert_eq!(errno.to_string(), "kill failed: errno 1");
    let spawn = OsError::Spawn {
        cmd: "launchctl",
        errno: 2,
    };
    assert_eq!(spawn.to_string(), "cannot start launchctl: errno 2");
    let timeout = OsError::Timeout { cmd: "log" };
    assert_eq!(timeout.to_string(), "log timed out");
    let capped = OsError::OutputCapped { cmd: "log" };
    assert_eq!(capped.to_string(), "log output exceeded the size cap");
    let exit = OsError::Exit {
        cmd: "log",
        code: 3,
        stderr: "boom".into(),
    };
    assert_eq!(exit.to_string(), "log exited with code 3: boom");
    let parse = OsError::Parse {
        what: "pid",
        detail: "not a number".into(),
    };
    assert_eq!(parse.to_string(), "cannot parse pid: not a number");
}

#[test]
fn os_error_is_a_std_error() {
    let err: &dyn std::error::Error = &OsError::Timeout { cmd: "log" };
    assert_eq!(err.to_string(), "log timed out");
}
