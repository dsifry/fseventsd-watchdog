use super::*;
use crate::config::PRODUCTION;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Real `launchctl print system/com.apple.fseventsd` output captured on
/// 2026-12-11, trimmed, plus one nested `pid` line that must be ignored.
const RUNNING: &str = "system/com.apple.fseventsd = {
\tactive count = 3
\tpath = /System/Library/LaunchDaemons/com.apple.fseventsd.plist
\ttype = LaunchDaemon
\tstate = running

\tprogram = /System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/FSEvents.framework/Versions/A/Support/fseventsd
\targuments = {
\t\t/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/FSEvents.framework/Versions/A/Support/fseventsd
\t}

\tdomain = system
\truns = 5
\tpid = 32084
\timmediate reason = inefficient
\tlast exit code = 0

\tendpoints = {
\t\t\"com.apple.fseventsd\" = {
\t\t\tport = 0x1234
\t\tpid = 9
\t\t}
\t}
}
";

/// The same job between instances: loaded, but no top-level `pid` line.
const WAITING: &str = "system/com.apple.fseventsd = {
\tstate = not running
\truns = 6
\tlast exit code = 0
}
";

#[test]
fn parses_running_job() {
    let job = parse_job(RUNNING, 0).unwrap();
    assert!(job.loaded);
    assert_eq!(job.pid, Pid::new(32084));
    assert_eq!(job.last_exit.as_deref(), Some("0"));
    assert_eq!(job.raw, vec!["pid = 32084", "last exit code = 0"]);
}

#[test]
fn no_pid_line_is_not_running() {
    let job = parse_job(WAITING, 0).unwrap();
    assert!(job.loaded);
    assert_eq!(job.pid, None);
    assert_eq!(job.last_exit.as_deref(), Some("0"));
}

#[test]
fn last_exit_keeps_whole_text() {
    let job = parse_job(
        "x = {\n\tlast exit code = 78: Function not implemented\n}\n",
        0,
    )
    .unwrap();
    assert_eq!(
        job.last_exit.as_deref(),
        Some("78: Function not implemented")
    );
    assert_eq!(job.pid, None);
}

#[test]
fn status_113_is_not_loaded() {
    let job = parse_job("Bad request.\n", 113).unwrap();
    assert_eq!(
        job,
        JobState {
            loaded: false,
            pid: None,
            last_exit: None,
            raw: Vec::new(),
        }
    );
}

#[test]
fn other_status_is_exit_error() {
    assert_eq!(
        parse_job("", 1).unwrap_err(),
        OsError::Exit {
            cmd: "launchctl",
            code: 1,
            stderr: String::new(),
        }
    );
}

#[test]
fn pid_1_is_parse_error() {
    assert_eq!(
        parse_job("x = {\n\tpid = 1\n}\n", 0).unwrap_err(),
        OsError::Parse {
            what: "launchctl pid",
            detail: "1".to_owned(),
        }
    );
}

#[test]
fn non_numeric_pid_is_parse_error() {
    assert_eq!(
        parse_job("x = {\n\tpid = 12ab\n}\n", 0).unwrap_err(),
        OsError::Parse {
            what: "launchctl pid",
            detail: "12ab".to_owned(),
        }
    );
}

/// A fake `launchctl` in a fresh directory, leaked to `&'static str`.
fn fake_launchctl(body: &str) -> &'static str {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("fswd-launchd-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("launchctl");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    Box::leak(path.to_str().unwrap().to_owned().into_boxed_str())
}

#[test]
fn real_launchd_runner_error_propagates() {
    let cfg = Config {
        launchctl: "/nonexistent/fswd-launchctl",
        ..PRODUCTION
    };
    let stop = AtomicBool::new(false);
    let err = RealLaunchd {
        cfg: &cfg,
        stop: &stop,
    }
    .job("com.example.job")
    .unwrap_err();
    assert_eq!(
        err,
        OsError::Spawn {
            cmd: "/nonexistent/fswd-launchctl",
            errno: libc::ENOENT,
        }
    );
}

#[test]
fn real_launchd_passes_print_and_label() {
    let fake = fake_launchctl(
        "[ \"$#\" = 2 ] && [ \"$1\" = print ] && [ \"$2\" = system/com.example.job ] || exit 7\nprintf 'x = {\\n\\tpid = 4242\\n}\\n'",
    );
    let cfg = Config {
        launchctl: fake,
        ..PRODUCTION
    };
    let stop = AtomicBool::new(false);
    let job = RealLaunchd {
        cfg: &cfg,
        stop: &stop,
    }
    .job("com.example.job")
    .unwrap();
    assert!(job.loaded);
    assert_eq!(job.pid, Pid::new(4242));
}

#[test]
fn real_launchd_exit_error_carries_stderr() {
    let fake = fake_launchctl("echo 'Bad request.'; echo '  boom  ' >&2; exit 5");
    let cfg = Config {
        launchctl: fake,
        ..PRODUCTION
    };
    let stop = AtomicBool::new(false);
    let err = RealLaunchd {
        cfg: &cfg,
        stop: &stop,
    }
    .job("com.example.job")
    .unwrap_err();
    assert_eq!(
        err,
        OsError::Exit {
            cmd: "launchctl",
            code: 5,
            stderr: "boom".to_owned(),
        }
    );
}

#[test]
fn real_launchd_honours_stop_flag() {
    let fake = fake_launchctl("sleep 30");
    let cfg = Config {
        launchctl: fake,
        ..PRODUCTION
    };
    let stop = AtomicBool::new(true);
    let err = RealLaunchd {
        cfg: &cfg,
        stop: &stop,
    }
    .job("com.example.job")
    .unwrap_err();
    assert_eq!(err, OsError::Timeout { cmd: fake });
}
