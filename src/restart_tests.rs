use super::*;
use crate::config::PRODUCTION;
use crate::logline::parse_line;
use crate::tests::fakes::{
    FakeClock, FakeLaunchd, FakeProcs, FakeSignals, SentSignal, SharedLog, job_with_pid, pid,
    snapshot,
};
use crate::timefmt::format_rfc3339;
use crate::traits::{JobState, Snapshot};
use crate::types::UtcMicros;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Wall-clock time when each test begins.
const WALL: UtcMicros = UtcMicros(1_800_000_000_000_000);
/// When the target fseventsd started: an hour before `WALL`.
const START: UtcMicros = UtcMicros(WALL.0 - 3_600_000_000);
/// The pid of the fseventsd being restarted.
const OLD: i64 = 1234;
/// The pid launchd gives the relaunched fseventsd.
const NEW: i64 = 5678;
/// 2 GiB, logged as `footprint_mib=2048`.
const TWO_GIB: u64 = 2 << 30;

const ROOT_HINT: &str = "the watchdog must run as root: run it with sudo, or reinstall it from https://dsifry.github.io/fseventsd-watchdog/";
const RELAUNCH_HINT_TEXT: &str =
    "launchd normally relaunches it within seconds; if this persists, reboot";

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A healthy snapshot of the target: right start, root, right binary.
fn good_snapshot() -> Snapshot {
    snapshot(TWO_GIB, START, 0, PRODUCTION.fseventsd_path)
}

fn errno(op: &'static str, errno: i32) -> OsError {
    OsError::Errno { op, errno }
}

/// A fake machine with a running, healthy fseventsd (pid `OLD`).
/// Launchd answers are scripted per test with `launchd_says`.
struct World {
    cfg: Config,
    clock: FakeClock,
    launchd: FakeLaunchd,
    procs: FakeProcs,
    signals: FakeSignals,
    log: SharedLog,
    /// The daemon's stop flag, as `restart` sees it.
    stop: Rc<AtomicBool>,
}

impl World {
    fn new() -> World {
        let clock = FakeClock::new(WALL);
        let log = SharedLog::new();
        let procs = FakeProcs::new();
        procs.set_snapshot(pid(OLD), good_snapshot());
        procs.set_alive(pid(OLD), true);
        World {
            cfg: PRODUCTION,
            launchd: FakeLaunchd::new(clock.clone()),
            signals: FakeSignals::new(clock.clone(), log.clone()),
            procs,
            clock,
            log,
            stop: Rc::new(AtomicBool::new(false)),
        }
    }

    /// Queues launchd answers for the fseventsd label: one per call,
    /// the last repeating. `Some(n)` is "running as pid n".
    fn launchd_says(&self, pids: &[Option<i64>]) {
        for p in pids {
            self.launchd
                .push(self.cfg.fseventsd_label, Ok(job_with_pid(p.map(pid))));
        }
    }

    fn target(&self) -> Target {
        Target {
            pid: pid(OLD),
            start: START,
        }
    }

    fn verify(&self) -> Result<(), String> {
        verify_identity(&self.cfg, &self.launchd, &self.procs, &self.target())
    }

    fn restart_with(&self, reason: &str, footprint: Option<u64>) -> RestartOutcome {
        let ctx = RestartCtx {
            cfg: &self.cfg,
            launchd: &self.launchd,
            procs: &self.procs,
            signals: &self.signals,
            clock: &self.clock,
            stop: &self.stop,
        };
        let mut log = self.log.clone();
        restart(&ctx, &self.target(), reason, footprint, &mut log)
    }

    fn restart(&self) -> RestartOutcome {
        self.restart_with("warning", Some(TWO_GIB))
    }

    /// The log lines without their timestamps.
    fn bodies(&self) -> Vec<String> {
        self.log
            .lines()
            .iter()
            .map(|line| line.split_once(' ').expect("timestamp").1.to_owned())
            .collect()
    }

    fn sent(&self) -> Vec<(Pid, Sig)> {
        self.signals.sent_pairs()
    }
}

const RESTART_LINE: &str = "INFO restart reason=warning pid=1234 footprint_mib=2048";

// ---------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------

/// One way the identity check must fail: how to break the world, and
/// the exact reason expected.
struct Mismatch {
    name: &'static str,
    /// The launchd answer (`None`: use the healthy one).
    launchd: Option<Result<JobState, OsError>>,
    /// The snapshot (`None`: use the healthy one).
    snapshot: Option<Snapshot>,
    reason: String,
}

fn mismatches() -> Vec<Mismatch> {
    let path = PRODUCTION.fseventsd_path;
    let from_snapshot = |name, snap: Snapshot, reason: String| Mismatch {
        name,
        launchd: None,
        snapshot: Some(snap),
        reason,
    };
    let from_launchd = |name, answer, reason: &str| Mismatch {
        name,
        launchd: Some(answer),
        snapshot: None,
        reason: reason.to_owned(),
    };
    vec![
        from_launchd(
            "launchd reports another pid",
            Ok(job_with_pid(Some(pid(NEW)))),
            "pid: launchd reports 5678, target is 1234",
        ),
        from_launchd(
            "launchd reports no running instance",
            Ok(job_with_pid(None)),
            "pid: launchd reports no running instance, target is 1234",
        ),
        from_launchd(
            "launchd error",
            Err(OsError::Timeout {
                cmd: "/bin/launchctl",
            }),
            "launchd: /bin/launchctl timed out",
        ),
        from_snapshot(
            "another binary",
            snapshot(TWO_GIB, START, 0, "/tmp/fseventsd"),
            format!("exe_path: /tmp/fseventsd is not {path}"),
        ),
        from_snapshot(
            "binary path with a suffix",
            snapshot(TWO_GIB, START, 0, &format!("{path}2")),
            format!("exe_path: {path}2 is not {path}"),
        ),
        from_snapshot(
            "path unreadable",
            Snapshot {
                exe_path: Err(errno("proc_pidpath", libc::ESRCH)),
                ..good_snapshot()
            },
            format!("exe_path: proc_pidpath failed: errno {}", libc::ESRCH),
        ),
        from_snapshot(
            "pid reused: other start time",
            snapshot(TWO_GIB, UtcMicros(START.0 + 1), 0, path),
            format!(
                "start: process started at {} us, target at {} us",
                START.0 + 1,
                START.0
            ),
        ),
        from_snapshot(
            "start unreadable",
            Snapshot {
                start: Err(errno("proc_pidinfo", libc::EPERM)),
                ..good_snapshot()
            },
            format!("start: proc_pidinfo failed: errno {}", libc::EPERM),
        ),
        from_snapshot(
            "not root's process",
            snapshot(TWO_GIB, START, 501, path),
            "uid: process runs as uid 501, not 0".to_owned(),
        ),
        from_snapshot(
            "uid unreadable",
            Snapshot {
                uid: Err(errno("proc_pidinfo", libc::EPERM)),
                ..good_snapshot()
            },
            format!("uid: proc_pidinfo failed: errno {}", libc::EPERM),
        ),
    ]
}

/// A world broken in the way `case` describes, from the first check on.
fn world_with(case: &Mismatch) -> World {
    let w = World::new();
    match &case.launchd {
        Some(answer) => w.launchd.push(w.cfg.fseventsd_label, answer.clone()),
        None => w.launchd_says(&[Some(OLD)]),
    }
    if let Some(snap) = &case.snapshot {
        w.procs.set_snapshot(pid(OLD), snap.clone());
    }
    w
}

#[test]
fn verify_identity_accepts_the_real_target() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    assert_eq!(w.verify(), Ok(()));
    assert_eq!(w.launchd.calls(), vec![PRODUCTION.fseventsd_label]);
    assert_eq!(w.procs.snapshot_calls(), 1);
}

#[test]
fn verify_identity_rejects_each_field_naming_it() {
    for case in mismatches() {
        let w = world_with(&case);
        assert_eq!(w.verify(), Err(case.reason.clone()), "{}", case.name);
    }
}

#[test]
fn verify_identity_takes_a_fresh_snapshot_every_time() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    assert_eq!(w.verify(), Ok(()));
    w.procs.set_snapshot(
        pid(OLD),
        snapshot(TWO_GIB, START, 501, w.cfg.fseventsd_path),
    );
    assert!(w.verify().is_err());
    assert_eq!(w.procs.snapshot_calls(), 2);
    assert_eq!(w.launchd.calls().len(), 2);
}

#[test]
fn verify_identity_uses_label_and_path_from_config() {
    let mut w = World::new();
    w.cfg.fseventsd_label = "test.label";
    w.cfg.fseventsd_path = "/test/fseventsd";
    // Nothing is queued for the production label, so asking for it fails.
    w.launchd_says(&[Some(OLD)]);
    w.procs
        .set_snapshot(pid(OLD), snapshot(1, START, 0, "/test/fseventsd"));
    assert_eq!(w.verify(), Ok(()));
    assert_eq!(w.launchd.calls(), vec!["test.label"]);
    // The production path is now the wrong one.
    w.procs.set_snapshot(pid(OLD), good_snapshot());
    assert!(w.verify().unwrap_err().starts_with("exe_path: "));
}

#[test]
fn verify_identity_reason_is_bounded() {
    // A huge launchctl stderr.
    let w = World::new();
    w.launchd.push(
        w.cfg.fseventsd_label,
        Err(OsError::Exit {
            cmd: "launchctl",
            code: 1,
            stderr: "x".repeat(1 << 20),
        }),
    );
    let reason = w.verify().unwrap_err();
    assert!(reason.starts_with("launchd: launchctl exited with code 1: xxx"));
    assert!(reason.ends_with("x..."));
    assert_eq!(reason.len(), MAX_DETAIL_BYTES + 3);

    // A huge path that is not UTF-8 (another process chooses these bytes).
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    w.procs.set_snapshot(
        pid(OLD),
        Snapshot {
            exe_path: Ok(vec![0xff; 4096]),
            ..good_snapshot()
        },
    );
    let reason = w.verify().unwrap_err();
    assert!(reason.starts_with("exe_path: \u{fffd}"));
    assert!(reason.len() <= MAX_DETAIL_BYTES + 3);
    assert!(reason.ends_with("..."));
}

#[test]
fn bounded_keeps_short_text_and_cuts_on_a_character_boundary() {
    assert_eq!(bounded("short"), "short");
    let exact = "a".repeat(MAX_DETAIL_BYTES);
    assert_eq!(bounded(&exact), exact);
    let over = "a".repeat(MAX_DETAIL_BYTES + 1);
    assert_eq!(bounded(&over), format!("{exact}..."));
    // 'é' is two bytes and straddles the limit: it is dropped whole.
    let straddling = format!("{}é", "a".repeat(MAX_DETAIL_BYTES - 1));
    assert_eq!(
        bounded(&straddling),
        format!("{}...", "a".repeat(MAX_DETAIL_BYTES - 1))
    );
}

#[test]
fn identity_mismatch_each_field_aborts_without_signal() {
    for case in mismatches() {
        let w = world_with(&case);
        let outcome = w.restart();
        assert_eq!(
            outcome,
            RestartOutcome::Aborted {
                reason: case.reason.clone(),
                term_sent: false
            },
            "{}",
            case.name
        );
        assert!(!outcome.sent_term(), "{}", case.name);
        assert_eq!(w.sent(), vec![], "{}: nothing may be signalled", case.name);

        let lines = w.log.lines();
        assert_eq!(lines.len(), 1, "{}: {lines:?}", case.name);
        let line = parse_line(&lines[0]).expect("a well-formed line");
        assert_eq!(line.level, Level::Warn, "{}", case.name);
        assert_eq!(line.event, Event::Skip, "{}", case.name);
        let field = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        assert_eq!(
            line.fields,
            vec![
                field("reason", "identity"),
                field("detail", &case.reason),
                field("term_sent", "false"),
            ],
            "{}",
            case.name
        );
        assert!(!w.log.text().contains(" restart "), "{}", case.name);
        // Nothing waited and nothing was polled.
        assert_eq!(w.clock.monotonic(), Duration::ZERO, "{}", case.name);
        assert_eq!(w.procs.is_alive_calls(), 0, "{}", case.name);
        assert_eq!(w.launchd.calls().len(), 1, "{}", case.name);
    }
}

#[test]
fn identity_skip_line_text() {
    let w = World::new();
    w.launchd_says(&[Some(NEW)]);
    w.restart();
    assert_eq!(
        w.log.text(),
        format!(
            "{} WARN skip reason=identity detail=\"pid: launchd reports 5678, target is 1234\" term_sent=false\n",
            format_rfc3339(WALL)
        )
    );
}

// ---------------------------------------------------------------------
// SIGTERM
// ---------------------------------------------------------------------

#[test]
fn restart_line_written_immediately_before_term() {
    let w = World::new();
    w.launchd_says(&[Some(OLD), Some(NEW)]);
    w.procs.set_alive(pid(OLD), false);
    w.restart();

    let sent = w.signals.sent();
    assert_eq!(
        sent[0],
        SentSignal {
            pid: pid(OLD),
            sig: Sig::Term,
            at: Duration::ZERO,
            // Exactly the restart line, and nothing after it, was in
            // the log when SIGTERM went out.
            log_before: vec![format!("{} {RESTART_LINE}", format_rfc3339(WALL))],
        }
    );
    // And the restart line is the first thing ever logged.
    assert_eq!(w.bodies()[0], RESTART_LINE);
}

#[test]
fn restart_line_shows_unknown_footprint_and_escapes_the_reason() {
    let w = World::new();
    w.launchd_says(&[Some(OLD), Some(NEW)]);
    w.procs.set_alive(pid(OLD), false);
    w.restart_with("size over\nlimit", None);
    assert_eq!(
        w.bodies()[0],
        "INFO restart reason=\"size over\\nlimit\" pid=1234 footprint_mib=?"
    );
    assert_eq!(w.log.lines().len(), 2);
}

#[test]
fn footprint_is_logged_in_whole_mebibytes() {
    let w = World::new();
    w.launchd_says(&[Some(OLD), Some(NEW)]);
    w.procs.set_alive(pid(OLD), false);
    w.restart_with("size", Some((3 << 20) + 5));
    assert_eq!(
        w.bodies()[0],
        "INFO restart reason=size pid=1234 footprint_mib=3"
    );
}

#[test]
fn term_exits_then_relaunch() {
    let w = World::new();
    // Identity check, then "between instances", then the new instance.
    w.launchd_says(&[Some(OLD), None, Some(NEW)]);
    // Alive at 0 ms and 250 ms after SIGTERM, gone at 500 ms.
    w.procs.set_alive_after(2, pid(OLD), false);

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: ms(1500)
        }
    );
    assert!(outcome.sent_term());
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(
        w.bodies(),
        vec![
            RESTART_LINE,
            "INFO restarted new_pid=5678 after_ms=1500 sigkill=false"
        ]
    );
    assert_eq!(w.procs.is_alive_calls(), 3);
    // Polled launchd at 500 ms (none) and 1500 ms (new pid).
    assert_eq!(w.launchd.calls().len(), 3);
    assert_eq!(w.clock.monotonic(), ms(1500));
    // The outcome line carries the wall time at which it was written.
    let last = parse_line(&w.log.lines()[1]).unwrap();
    assert_eq!(last.at, UtcMicros(WALL.0 + 1_000_000));
    // Only the non-interruptible sleep is used.
    assert_eq!(w.clock.interruptible_sleeps(), 0);
}

#[test]
fn signal_error_is_signalfailed() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    let refused = errno("kill", libc::EPERM);
    w.signals.fail_on(Sig::Term, refused.clone());

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::SignalFailed {
            signal: Sig::Term,
            error: refused
        }
    );
    // The attempt counts: the caller starts the cooldown.
    assert!(outcome.sent_term());
    // But nothing reached fseventsd: the caller keeps its warning.
    assert!(!outcome.term_delivered());
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(
        w.bodies(),
        vec![
            RESTART_LINE.to_owned(),
            format!(
                "ERROR error what=sigterm pid=1234 detail=\"kill failed: errno {}\" hint=\"{ROOT_HINT}\"",
                libc::EPERM
            ),
        ]
    );
    // Nothing further: no waiting, no polling.
    assert_eq!(w.procs.is_alive_calls(), 0);
    assert_eq!(w.launchd.calls().len(), 1);
    assert_eq!(w.clock.monotonic(), Duration::ZERO);
}

// ---------------------------------------------------------------------
// SIGKILL
// ---------------------------------------------------------------------

/// `is_alive` calls made while waiting out SIGTERM: at 0 ms, then every
/// 250 ms up to and including 10 s.
const TERM_WAIT_CHECKS: usize = 41;
/// The same for the 5 s wait after SIGKILL.
const KILL_WAIT_CHECKS: usize = 21;

#[test]
fn term_ignored_then_kill() {
    let w = World::new();
    // First identity check, second identity check, then the new instance.
    w.launchd_says(&[Some(OLD), Some(OLD), Some(NEW)]);
    // Ignores SIGTERM for the whole wait; dies on SIGKILL.
    w.procs.set_alive_after(TERM_WAIT_CHECKS, pid(OLD), false);

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: secs(10)
        }
    );
    assert!(outcome.sent_term());
    let sent = w.signals.sent();
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term), (pid(OLD), Sig::Kill)]);
    assert_eq!(sent[0].at, Duration::ZERO);
    assert_eq!(sent[1].at, secs(10), "SIGKILL only after the full 10 s");
    assert_eq!(
        w.bodies(),
        vec![
            RESTART_LINE,
            "INFO restarted new_pid=5678 after_ms=10000 sigkill=true"
        ]
    );
    assert_eq!(w.procs.is_alive_calls(), TERM_WAIT_CHECKS + 1);
    // One snapshot per identity check and per "still alive" answer.
    assert_eq!(w.procs.snapshot_calls(), 2 + TERM_WAIT_CHECKS);
    assert_eq!(w.clock.interruptible_sleeps(), 0);
}

#[test]
fn identity_changes_before_kill_aborts_kill() {
    for case in mismatches() {
        // A start-time change makes the process count as exited (see
        // pid_reused_during_term_wait_counts_as_exited), so it never
        // reaches the second identity check.
        if case.reason.starts_with("start: ") {
            continue;
        }
        let w = World::new();
        // The first check passes; the world breaks before the second.
        w.launchd_says(&[Some(OLD)]);
        match &case.launchd {
            Some(answer) => w.launchd.push(w.cfg.fseventsd_label, answer.clone()),
            None => w.launchd_says(&[Some(OLD)]),
        }
        if let Some(snap) = &case.snapshot {
            // Snapshots answered before the second check: the first
            // check's, plus one per "still alive" answer.
            w.procs
                .set_snapshot_after(1 + TERM_WAIT_CHECKS, pid(OLD), snap.clone());
        }

        let outcome = w.restart();

        assert_eq!(
            outcome,
            RestartOutcome::Aborted {
                reason: case.reason.clone(),
                term_sent: true
            },
            "{}",
            case.name
        );
        assert!(outcome.sent_term(), "{}", case.name);
        assert_eq!(
            w.sent(),
            vec![(pid(OLD), Sig::Term)],
            "{}: SIGKILL must not be sent",
            case.name
        );
        let lines = w.log.lines();
        assert_eq!(lines.len(), 2, "{}: {lines:?}", case.name);
        let line = parse_line(&lines[1]).expect("a well-formed line");
        assert_eq!(line.level, Level::Warn, "{}", case.name);
        assert_eq!(line.event, Event::Skip, "{}", case.name);
        let field = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        assert_eq!(
            line.fields,
            vec![
                field("reason", "identity"),
                field("detail", &case.reason),
                field("term_sent", "true"),
            ],
            "{}",
            case.name
        );
        // Stops there: two launchd calls, no relaunch polling.
        assert_eq!(w.launchd.calls().len(), 2, "{}", case.name);
        assert_eq!(w.clock.monotonic(), secs(10), "{}", case.name);
    }
}

#[test]
fn kill_send_fails() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    let gone = errno("kill", libc::ESRCH);
    w.signals.fail_on(Sig::Kill, gone.clone());

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::SignalFailed {
            signal: Sig::Kill,
            error: gone
        }
    );
    assert!(outcome.sent_term());
    // SIGTERM did reach fseventsd; the failed SIGKILL does not undo that.
    assert!(outcome.term_delivered());
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term), (pid(OLD), Sig::Kill)]);
    assert_eq!(
        w.bodies(),
        vec![
            RESTART_LINE.to_owned(),
            format!(
                "ERROR error what=sigkill pid=1234 detail=\"kill failed: errno {}\"",
                libc::ESRCH
            ),
        ]
    );
    // No wait after the failed SIGKILL and no relaunch polling.
    assert_eq!(w.procs.is_alive_calls(), TERM_WAIT_CHECKS);
    assert_eq!(w.launchd.calls().len(), 2);
    assert_eq!(w.clock.monotonic(), secs(10));
}

#[test]
fn still_alive_after_kill_goes_to_relaunch_poll() {
    let w = World::new();
    // Two identity checks, one poll still showing the old pid, then new.
    w.launchd_says(&[Some(OLD), Some(OLD), Some(OLD), Some(NEW)]);
    // The process never goes away, not even after SIGKILL.

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: secs(16)
        }
    );
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term), (pid(OLD), Sig::Kill)]);
    // Waited the full 10 s, then the full 5 s, and only then polled.
    assert_eq!(
        w.procs.is_alive_calls(),
        TERM_WAIT_CHECKS + KILL_WAIT_CHECKS
    );
    assert_eq!(
        w.bodies()[1],
        "INFO restarted new_pid=5678 after_ms=16000 sigkill=true"
    );
    assert_eq!(w.clock.interruptible_sleeps(), 0);
}

#[test]
fn pid_reused_during_term_wait_counts_as_exited() {
    let w = World::new();
    w.launchd_says(&[Some(OLD), Some(NEW)]);
    // The pid stays alive for ever, but after the identity check's
    // snapshot it belongs to a process with another start time.
    w.procs.set_snapshot_after(
        1,
        pid(OLD),
        snapshot(1, UtcMicros(START.0 + 5_000_000), 0, w.cfg.fseventsd_path),
    );

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: Duration::ZERO
        }
    );
    assert_eq!(
        w.sent(),
        vec![(pid(OLD), Sig::Term)],
        "the new owner of the pid must never get SIGKILL"
    );
    assert_eq!(w.procs.is_alive_calls(), 1);
}

/// A snapshot of the target whose start time cannot be read.
fn start_unreadable() -> Snapshot {
    Snapshot {
        start: Err(errno("proc_pidinfo", libc::EIO)),
        ..good_snapshot()
    }
}

#[test]
fn one_unreadable_start_during_term_wait_is_not_proof_of_exit() {
    let w = World::new();
    // Both identity checks pass, then the new instance appears.
    w.launchd_says(&[Some(OLD), Some(OLD), Some(NEW)]);
    // fseventsd ignores SIGTERM. One start-time read fails (the first
    // "still running?" look), every later one works again.
    w.procs.set_snapshot_after(1, pid(OLD), start_unreadable());
    w.procs.set_snapshot_after(2, pid(OLD), good_snapshot());
    w.procs.set_alive_after(TERM_WAIT_CHECKS, pid(OLD), false);

    let outcome = w.restart();

    assert_eq!(
        w.sent(),
        vec![(pid(OLD), Sig::Term), (pid(OLD), Sig::Kill)],
        "a live fseventsd that ignores SIGTERM must still get SIGKILL"
    );
    assert_eq!(w.signals.sent()[1].at, secs(10), "after the full wait");
    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: secs(10)
        }
    );
    assert_eq!(w.procs.is_alive_calls(), TERM_WAIT_CHECKS + 1);
}

#[test]
fn start_unreadable_for_the_whole_term_wait_aborts_before_kill() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    // Alive, but from the first look on its start time cannot be read:
    // not known to have exited, and not verified either.
    w.procs.set_snapshot_after(1, pid(OLD), start_unreadable());

    let outcome = w.restart();

    // The wait runs its full 10 s, then the full identity check (which
    // needs the start time) refuses SIGKILL.
    assert_eq!(
        outcome,
        RestartOutcome::Aborted {
            reason: format!("start: proc_pidinfo failed: errno {}", libc::EIO),
            term_sent: true
        }
    );
    assert_eq!(
        w.sent(),
        vec![(pid(OLD), Sig::Term)],
        "never SIGKILL a process whose identity is not verified"
    );
    assert_eq!(w.procs.is_alive_calls(), TERM_WAIT_CHECKS);
    assert_eq!(w.clock.monotonic(), secs(10));
    // Two identity checks, no relaunch polling.
    assert_eq!(w.launchd.calls().len(), 2);
}

#[test]
fn unreadable_start_then_gone_counts_as_exited() {
    let w = World::new();
    w.launchd_says(&[Some(OLD), Some(NEW)]);
    // The first look cannot read the start time; by the second look,
    // 250 ms later, the process is gone.
    w.procs.set_snapshot_after(1, pid(OLD), start_unreadable());
    w.procs.set_alive_after(1, pid(OLD), false);

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: ms(250)
        }
    );
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.procs.is_alive_calls(), 2);
}

// ---------------------------------------------------------------------
// Relaunch polling and the 50 s budget
// ---------------------------------------------------------------------

#[test]
fn never_relaunches_is_notback_within_50s() {
    let w = World::new();
    // The old instance is gone at once and nothing replaces it.
    w.launchd_says(&[Some(OLD), None]);
    w.procs.set_alive(pid(OLD), false);
    // Every launchctl call takes its full 10 s deadline.
    w.launchd.set_advance_per_call(secs(10));

    let outcome = w.restart();

    assert_eq!(outcome, RestartOutcome::NotBack);
    assert!(outcome.sent_term());
    let term_at = w.signals.sent()[0].at;
    assert_eq!(term_at, secs(10), "the identity check's own launchctl call");
    let spent = w.clock.monotonic() - term_at;
    assert!(spent <= POST_SIGTERM_BUDGET, "spent {spent:?}");
    // Polls start 0, 11, 22 and 33 s after SIGTERM; at 44 s only 6 s
    // remain, less than one launchctl deadline, so no fifth poll.
    assert_eq!(spent, secs(44));
    assert_eq!(w.launchd.calls().len(), 1 + 4);
    assert_eq!(
        w.bodies(),
        vec![
            RESTART_LINE.to_owned(),
            format!(
                "ERROR error what=relaunch pid=1234 waited_ms=44000 sigkill=false hint=\"{RELAUNCH_HINT_TEXT}\""
            ),
        ]
    );
    assert_eq!(w.clock.interruptible_sleeps(), 0);
}

#[test]
fn last_poll_starts_when_exactly_one_deadline_remains() {
    let w = World::new();
    // launchd keeps reporting the old pid: that is not a relaunch.
    w.launchd_says(&[Some(OLD)]);
    w.procs.set_alive(pid(OLD), false);

    let outcome = w.restart();

    assert_eq!(outcome, RestartOutcome::NotBack);
    // Instant fake launchctl: polls at 0, 1, ..., 40 s (41 polls). At
    // 40 s exactly 10 s remain, which is still enough; at 41 s it is not.
    assert_eq!(w.launchd.calls().len(), 1 + 41);
    assert_eq!(w.clock.monotonic(), secs(41));
}

#[test]
fn poll_cutoff_uses_the_configured_launchctl_deadline() {
    let mut w = World::new();
    w.cfg.launchctl_deadline = secs(20);
    w.launchd_says(&[Some(OLD), None]);
    w.procs.set_alive(pid(OLD), false);

    assert_eq!(w.restart(), RestartOutcome::NotBack);
    // Polls at 0..=30 s: the last one may start when 20 s remain.
    assert_eq!(w.launchd.calls().len(), 1 + 31);
}

#[test]
fn budget_is_a_hard_stop_even_with_a_zero_deadline() {
    let mut w = World::new();
    w.cfg.launchctl_deadline = Duration::ZERO;
    w.launchd_says(&[Some(OLD), None]);
    w.procs.set_alive(pid(OLD), false);
    w.launchd.set_advance_per_call(ms(400));

    assert_eq!(w.restart(), RestartOutcome::NotBack);
    let term_at = w.signals.sent()[0].at;
    // Each round is 0.4 s of launchctl plus a 1 s sleep. The 36th poll
    // ends at 49.4 s; the sleep after it is cut to the 0.6 s left, so
    // the sequence ends at exactly 50 s and never polls again.
    assert_eq!(w.clock.monotonic() - term_at, POST_SIGTERM_BUDGET);
    assert_eq!(w.launchd.calls().len(), 1 + 36);
}

#[test]
fn budget_counts_the_term_and_kill_waits() {
    let w = World::new();
    // Never dies and launchd never shows another pid.
    w.launchd_says(&[Some(OLD)]);

    let outcome = w.restart();

    assert_eq!(outcome, RestartOutcome::NotBack);
    assert!(outcome.sent_term());
    // 10 s + 5 s of waiting, then polls at 15..=40 s.
    assert_eq!(w.launchd.calls().len(), 2 + 26);
    assert_eq!(w.clock.monotonic(), secs(41));
    assert_eq!(
        w.bodies()[1],
        format!(
            "ERROR error what=relaunch pid=1234 waited_ms=41000 sigkill=true hint=\"{RELAUNCH_HINT_TEXT}\""
        )
    );
}

#[test]
fn relaunch_error_line_bounds_echoed_stderr() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    w.launchd.push(
        w.cfg.fseventsd_label,
        Err(OsError::Exit {
            cmd: "launchctl",
            code: 1,
            stderr: "boom ".repeat(100_000),
        }),
    );
    w.procs.set_alive(pid(OLD), false);

    assert_eq!(w.restart(), RestartOutcome::NotBack);

    let lines = w.log.lines();
    assert_eq!(lines.len(), 2);
    let line = parse_line(&lines[1]).expect("a well-formed line");
    assert_eq!(line.level, Level::Error);
    assert_eq!(line.event, Event::Error);
    let detail = &line.fields.iter().find(|(k, _)| k == "detail").unwrap().1;
    assert!(detail.starts_with("launchctl exited with code 1: boom boom"));
    assert!(detail.ends_with("..."));
    assert_eq!(detail.len(), MAX_DETAIL_BYTES + 3);
    assert_eq!(
        line.fields.last().unwrap(),
        &("hint".to_owned(), RELAUNCH_HINT_TEXT.to_owned())
    );
}

#[test]
fn launchd_error_then_recovery_during_poll_is_relaunched() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    w.launchd.push(
        w.cfg.fseventsd_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
    w.launchd_says(&[Some(NEW)]);
    w.procs.set_alive(pid(OLD), false);

    assert_eq!(
        w.restart(),
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: secs(1)
        }
    );
}

#[test]
fn stale_launchd_error_is_not_reported_after_a_good_answer() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    w.launchd.push(
        w.cfg.fseventsd_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
    // After the one error launchd answers again: no instance, for ever.
    w.launchd_says(&[None]);
    w.procs.set_alive(pid(OLD), false);

    assert_eq!(w.restart(), RestartOutcome::NotBack);
    assert!(!w.log.text().contains("detail="));
}

// ---------------------------------------------------------------------
// A stop request (SIGTERM to the watchdog itself)
// ---------------------------------------------------------------------

#[test]
fn stop_during_the_first_identity_check_abandons_before_term() {
    let w = World::new();
    // Identity would pass, and a restart would relaunch as NEW.
    w.launchd_says(&[Some(OLD), Some(NEW)]);
    w.procs.set_alive(pid(OLD), false);
    // The identity check's launchctl call takes 1 s, and the stop
    // request arrives while it runs. That launchd ignores the stop
    // flag, so the call itself finishes normally.
    w.launchd.set_advance_per_call(secs(1));
    w.clock.set_stop_at(secs(1), w.stop.clone());

    let outcome = w.restart();

    assert_eq!(outcome, RestartOutcome::Abandoned);
    assert!(!outcome.sent_term(), "no cooldown, no rate count");
    assert!(w.stop.load(Ordering::SeqCst), "the stop did arrive");
    assert_eq!(w.launchd.calls().len(), 1, "only the identity check ran");
    assert_eq!(w.sent(), vec![], "nothing may be signalled");
    assert_eq!(w.bodies(), Vec::<String>::new(), "no restart line");
    assert_eq!(w.procs.is_alive_calls(), 0, "no wait for an exit");
}

#[test]
fn stop_set_before_the_call_abandons_before_term() {
    // The caller checks the flag first, but `restart` does not rely on
    // that: whenever the flag is up before SIGTERM, nothing is sent.
    let w = World::new();
    w.launchd_says(&[Some(OLD), Some(NEW)]);
    w.procs.set_alive(pid(OLD), false);
    w.stop.store(true, Ordering::SeqCst);

    assert_eq!(w.restart(), RestartOutcome::Abandoned);
    assert_eq!(w.sent(), vec![]);
    assert_eq!(w.bodies(), Vec::<String>::new());
}

#[test]
fn stop_with_a_failed_identity_check_still_logs_the_skip() {
    // A failed identity check is reported as such even when a stop is
    // pending; either way nothing is signalled.
    let w = World::new();
    w.launchd_says(&[Some(NEW)]);
    w.stop.store(true, Ordering::SeqCst);

    let outcome = w.restart();

    assert!(
        matches!(
            outcome,
            RestartOutcome::Aborted {
                term_sent: false,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(w.sent(), vec![]);
    assert_eq!(w.bodies().len(), 1);
    assert!(w.bodies()[0].starts_with("WARN skip reason=identity "));
}

#[test]
fn stop_arriving_with_term_completes_the_sequence() {
    // The earliest moment a stop can no longer abandon the attempt:
    // the flag goes up as SIGTERM goes out.
    let w = World::new();
    w.launchd_says(&[Some(OLD), None, Some(NEW)]);
    w.procs.set_alive_after(2, pid(OLD), false);
    w.signals.raise_on_send(w.stop.clone());

    let outcome = w.restart();

    assert!(w.stop.load(Ordering::SeqCst), "the stop did arrive");
    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: ms(1500)
        }
    );
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.bodies().len(), 2, "restart, then restarted");
}

#[test]
fn stop_after_term_completes_the_sequence() {
    let w = World::new();
    w.launchd_says(&[Some(OLD), None, Some(NEW)]);
    // Alive at 0 ms and 250 ms after SIGTERM, gone at 500 ms.
    w.procs.set_alive_after(2, pid(OLD), false);
    // The stop request arrives 250 ms after SIGTERM.
    w.clock.set_stop_at(ms(250), w.stop.clone());

    let outcome = w.restart();

    assert!(w.stop.load(Ordering::SeqCst), "the stop did arrive");
    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: ms(1500)
        }
    );
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(
        w.bodies(),
        vec![
            RESTART_LINE,
            "INFO restarted new_pid=5678 after_ms=1500 sigkill=false"
        ]
    );
    assert_eq!(w.clock.interruptible_sleeps(), 0);
}

// ---------------------------------------------------------------------
// RestartOutcome
// ---------------------------------------------------------------------

/// A failed send of `signal`.
fn signal_failed(signal: Sig) -> RestartOutcome {
    RestartOutcome::SignalFailed {
        signal,
        error: errno("kill", libc::EPERM),
    }
}

#[test]
fn term_delivered_for_each_outcome() {
    let aborted = |term_sent| RestartOutcome::Aborted {
        reason: "pid: changed".to_owned(),
        term_sent,
    };
    assert!(
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: secs(1)
        }
        .term_delivered()
    );
    assert!(RestartOutcome::NotBack.term_delivered());
    // The one case where an attempt is not a delivery: SIGTERM itself
    // could not be sent.
    assert!(!signal_failed(Sig::Term).term_delivered());
    // SIGKILL is only tried after SIGTERM went out.
    assert!(signal_failed(Sig::Kill).term_delivered());
    assert!(aborted(true).term_delivered());
    assert!(!aborted(false).term_delivered());
    assert!(!RestartOutcome::Abandoned.term_delivered());
}

#[test]
fn sent_term_for_each_outcome() {
    let aborted = |term_sent| RestartOutcome::Aborted {
        reason: "pid: changed".to_owned(),
        term_sent,
    };
    assert!(
        RestartOutcome::Relaunched {
            new_pid: pid(NEW),
            after: secs(1)
        }
        .sent_term()
    );
    assert!(RestartOutcome::NotBack.sent_term());
    assert!(signal_failed(Sig::Term).sent_term());
    assert!(signal_failed(Sig::Kill).sent_term());
    assert!(aborted(true).sent_term());
    assert!(!aborted(false).sent_term());
    assert!(!RestartOutcome::Abandoned.sent_term());
}

// ---------------------------------------------------------------------
// A replacement that reuses the target's pid
// ---------------------------------------------------------------------

/// When the replacement instance started: five seconds after `WALL`.
const NEW_START: UtcMicros = UtcMicros(WALL.0 + 5_000_000);

#[test]
fn replacement_reusing_the_pid_is_recognised_by_its_start_time() {
    let w = World::new();
    // launchd reports the same pid before and after.
    w.launchd_says(&[Some(OLD)]);
    // The target exits on SIGTERM; after the identity check's snapshot
    // the pid belongs to a new instance with a later start.
    w.procs.set_alive(pid(OLD), false);
    w.procs
        .set_snapshot_after(1, pid(OLD), snapshot(1, NEW_START, 0, w.cfg.fseventsd_path));

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(OLD),
            after: Duration::ZERO
        }
    );
    assert_eq!(
        w.bodies(),
        vec![
            RESTART_LINE,
            "INFO restarted new_pid=1234 after_ms=0 sigkill=false"
        ]
    );
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term)]);
}

#[test]
fn replacement_reusing_the_pid_is_recognised_on_a_later_poll() {
    let w = World::new();
    // launchd has nothing for one poll, then reports the old pid again.
    w.launchd_says(&[Some(OLD), None, Some(OLD)]);
    w.procs.set_alive(pid(OLD), false);
    w.procs
        .set_snapshot_after(1, pid(OLD), snapshot(1, NEW_START, 0, w.cfg.fseventsd_path));

    let outcome = w.restart();

    assert_eq!(
        outcome,
        RestartOutcome::Relaunched {
            new_pid: pid(OLD),
            after: secs(1)
        }
    );
}

#[test]
fn same_pid_with_the_same_start_is_not_a_relaunch() {
    let w = World::new();
    // The target never goes away: same pid, same start, to the end.
    w.launchd_says(&[Some(OLD)]);

    let outcome = w.restart();

    assert_eq!(outcome, RestartOutcome::NotBack);
    assert_eq!(w.log.lines().len(), 2);
    assert!(w.bodies()[1].starts_with("ERROR error what=relaunch pid=1234"));
}

#[test]
fn same_pid_with_an_unreadable_start_is_not_a_relaunch() {
    let w = World::new();
    w.launchd_says(&[Some(OLD)]);
    // Gone (as far as `is_alive` says), launchd still reports the pid,
    // and nothing about it can be read: no proof of a new instance.
    w.procs.set_alive(pid(OLD), false);
    w.procs.set_snapshot_after(1, pid(OLD), start_unreadable());

    let outcome = w.restart();

    assert_eq!(outcome, RestartOutcome::NotBack);
    assert_eq!(w.sent(), vec![(pid(OLD), Sig::Term)]);
}
