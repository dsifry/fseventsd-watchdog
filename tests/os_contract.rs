//! Contract tests against the real macOS tools. Read-only: they never
//! change or signal anything on the system.

use fseventsd_watchdog::config::Config;
use fseventsd_watchdog::config::PRODUCTION;
use fseventsd_watchdog::os::launchd::RealLaunchd;
use fseventsd_watchdog::os::logsearch::{RealLogSearch, is_record_header, poll_since};
use fseventsd_watchdog::os::procs::RealProcs;
use fseventsd_watchdog::runner;
use fseventsd_watchdog::traits::{Launchd, LogSearch, Procs, Window};
use fseventsd_watchdog::types::{OsError, Pid, UtcMicros};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[test]
fn launchctl_fseventsd_has_pid_and_path() {
    let stop = AtomicBool::new(false);
    let launchd = RealLaunchd {
        cfg: &PRODUCTION,
        stop: &stop,
    };
    let job = launchd
        .job(PRODUCTION.fseventsd_label)
        .expect("launchctl print system/com.apple.fseventsd works without root");
    assert!(job.loaded, "fseventsd job is loaded: {job:?}");
    let pid = job.pid.expect("fseventsd is running");
    assert_eq!(
        RealProcs.snapshot(pid).exe_path,
        Ok(PRODUCTION.fseventsd_path.as_bytes().to_vec()),
        "the launchd pid runs the fseventsd executable"
    );
}

/// The pid launchd reports for fseventsd right now.
fn fseventsd_pid() -> Pid {
    let stop = AtomicBool::new(false);
    let launchd = RealLaunchd {
        cfg: &PRODUCTION,
        stop: &stop,
    };
    launchd
        .job(PRODUCTION.fseventsd_label)
        .expect("launchctl print works without root")
        .pid
        .expect("fseventsd is running")
}

/// True when `result` is the "not permitted" error of system call `op`.
fn is_eperm<T>(result: &Result<T, OsError>, op: &str) -> bool {
    matches!(result, Err(OsError::Errno { op: o, errno }) if *o == op && *errno == libc::EPERM)
}

/// F1: the running fseventsd is the executable the watchdog expects.
/// Its path is readable by anyone; its footprint, start time and uid
/// are readable only by root, and each fails on its own (oxk.38).
#[test]
fn fseventsd_path_matches_f1() {
    let snap = RealProcs.snapshot(fseventsd_pid());
    assert_eq!(
        snap.exe_path,
        Ok(PRODUCTION.fseventsd_path.as_bytes().to_vec())
    );
    // SAFETY: geteuid has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        assert!(snap.footprint.is_ok(), "{snap:?}");
        assert!(snap.start.is_ok(), "{snap:?}");
        assert_eq!(snap.uid, Ok(0));
    } else {
        assert!(is_eperm(&snap.footprint, "proc_pid_rusage"), "{snap:?}");
        assert!(is_eperm(&snap.start, "proc_pidinfo"), "{snap:?}");
        assert!(is_eperm(&snap.uid, "proc_pidinfo"), "{snap:?}");
    }
}

const LOG_TOOL: &str = "/usr/bin/log";
const LOGGER_TOOL: &str = "/usr/bin/logger";

/// The current wall clock as `UtcMicros`.
fn wall_now() -> UtcMicros {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    UtcMicros(i64::try_from(d.as_micros()).unwrap())
}

/// True if `tool` exists; otherwise says so on stderr (never on macOS).
fn have(tool: &str) -> bool {
    let present = Path::new(tool).exists();
    if !present {
        eprintln!("skipping: {tool} is missing");
    }
    present
}

#[test]
fn real_predicate_runs() {
    if !have(LOG_TOOL) {
        return;
    }
    let result = RealLogSearch {
        cfg: &PRODUCTION,
        predicate: PRODUCTION.predicate,
        image: PRODUCTION.fseventsd_image,
    }
    .search(
        Window::Last(Duration::from_secs(120)),
        PRODUCTION.log_deadline,
        None,
    )
    .expect("the production predicate runs against the real log");
    assert!(result.argv.contains(&"120s".to_owned()));
}

#[test]
fn real_records_parse_or_are_known() {
    if !have(LOG_TOOL) {
        return;
    }
    // Wider cap than production: 30 s of log measured 4-8 MB here.
    let cfg = Config {
        output_cap: 64 << 20,
        ..PRODUCTION
    };
    let out = runner::run(
        LOG_TOOL,
        &[
            "show",
            "--style",
            "compact",
            "--timezone",
            "UTC",
            "--last",
            "10s",
        ],
        cfg.log_deadline,
        cfg.output_cap,
        None,
    )
    .expect("log show runs");
    assert_eq!(out.status, 0, "stderr: {}", out.stderr);
    for line in out.stdout.lines() {
        assert!(
            is_known_line(line),
            "timestamped line is not a record header: {line:?}"
        );
    }
}

/// Record-type code of `log show` marker lines (for example
/// `=== system wallclock time adjusted`). They are not log records.
const MARKER_TYPE: &str = "Ts";

/// True if `line` is a record header, a non-timestamped line (header,
/// continuation), or a known marker line. False for any other timestamped line.
fn is_known_line(line: &str) -> bool {
    if is_record_header(line) || line.starts_with("Timestamp ") {
        return true;
    }
    let starts_with_timestamp = line.len() >= 23
        && line.is_char_boundary(23)
        && fseventsd_watchdog::timefmt::parse_compact(&line[..23]).is_some();
    if !starts_with_timestamp {
        return true;
    }
    line[23..].split_whitespace().next() == Some(MARKER_TYPE)
}

#[test]
fn line_classifier_accepts_markers_and_rejects_unknown_formats() {
    let header = "2026-12-11 19:49:24.951 Df fseventsd[1:a] m";
    let marker = "2026-12-11 19:49:24.951 Ts [0:0] === system wallclock time adjusted";
    let unknown = "2026-12-11 19:49:24.951 Zz something new";
    assert!(is_known_line(header));
    assert!(is_known_line(marker));
    assert!(is_known_line("  continuation line"));
    assert!(is_known_line("Timestamp               Ty Process[PID:TID]"));
    assert!(!is_known_line(unknown));
    assert!(!is_known_line("2026-12-11 19:49:24.951"));
}

#[test]
fn logger_probe_round_trip() {
    if !have(LOG_TOOL) || !have(LOGGER_TOOL) {
        return;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let probe = format!("fswd-probe-{}-{nanos}", std::process::id());
    let written = wall_now();
    let status = Command::new(LOGGER_TOOL).arg(&probe).status().unwrap();
    assert!(status.success());
    let predicate = format!("process == \"logger\" AND eventMessage == \"{probe}\"");
    let search = RealLogSearch {
        cfg: &PRODUCTION,
        predicate: &predicate,
        image: "logger",
    };
    let one_hour = Duration::from_secs(3600);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = wall_now();
        let since = poll_since(now, None, UtcMicros(now.0 - one_hour.as_micros() as i64));
        let result = search
            .search(Window::Since(since), PRODUCTION.log_deadline, None)
            .expect("probe search runs");
        if let Some(found) = result.matches.first() {
            assert_eq!(result.matches.len(), 1, "one probe record: {result:?}");
            let skew = (found.at.0 - written.0).abs();
            assert!(skew < 5_000_000, "timestamp within 5 s of write: {skew} us");
            return;
        }
        assert!(
            Instant::now() < deadline,
            "probe never appeared: {result:?}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}
