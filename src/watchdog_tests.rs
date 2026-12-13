use super::*;
use crate::config::{COOLDOWN, PRODUCTION, TICK};
use crate::logline::parse_line;
use crate::tests::fakes::{
    FakeClock, FakeLaunchd, FakeLogSearch, FakeProcs, FakeSignals, SearchRequest, SharedLog, found,
    job_with_pid, pid, snapshot,
};
use crate::timefmt::format_rfc3339;
use crate::traits::{Match, Snapshot, Window};
use crate::types::{OsError, Sig, UtcMicros};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Wall-clock time of the first tick.
const WALL: UtcMicros = UtcMicros(1_800_000_000_000_000);
/// One second in microseconds.
const SEC: i64 = 1_000_000;
/// When the first fseventsd started: an hour before the first tick.
const START: UtcMicros = UtcMicros(WALL.0 - 3600 * SEC);
/// The first fseventsd's pid.
const OLD: i64 = 1234;
/// The pid launchd gives the relaunched fseventsd.
const NEW: i64 = 5678;
/// A healthy footprint: 100 MiB.
const SMALL: u64 = 100 << 20;
/// A bloated footprint: 2 GiB.
const BIG: u64 = 2 << 30;

const ROOT_HINT: &str = "the watchdog must run as root: run it with sudo, or reinstall it from https://dsifry.github.io/fseventsd-watchdog/";
const TIMEOUT_HINT: &str = "the system may be overloaded; it will retry";
const RELAUNCH_HINT: &str =
    "launchd normally relaunches it within seconds; if this persists, reboot";
const RATE_HINT: &str = "fseventsd is being restarted unusually often; look at the workload";

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// `base` moved by `s` seconds.
fn plus(base: UtcMicros, s: i64) -> UtcMicros {
    UtcMicros(base.0 + s * SEC)
}

fn log_timeout() -> OsError {
    OsError::Timeout {
        cmd: "/usr/bin/log",
    }
}

type Wd<'a> = Watchdog<
    'a,
    FakeLaunchd,
    FakeLaunchd,
    FakeProcs,
    FakeSignals,
    FakeLogSearch,
    FakeClock,
    SharedLog,
>;

/// A fake machine. By default fseventsd runs as `OLD`, started an hour
/// ago, small; a restart of `OLD` passes identity and relaunches `NEW`.
struct World {
    cfg: Config,
    stop: Rc<AtomicBool>,
    clock: FakeClock,
    launchd: FakeLaunchd,
    restart_launchd: FakeLaunchd,
    procs: FakeProcs,
    signals: FakeSignals,
    search: FakeLogSearch,
    log: SharedLog,
}

impl World {
    fn new() -> World {
        let clock = FakeClock::new(WALL);
        let log = SharedLog::new();
        let w = World {
            cfg: PRODUCTION,
            stop: Rc::new(AtomicBool::new(false)),
            launchd: FakeLaunchd::new(clock.clone()),
            restart_launchd: FakeLaunchd::new(clock.clone()),
            procs: FakeProcs::new(),
            signals: FakeSignals::new(clock.clone(), log.clone()),
            search: FakeLogSearch::new(clock.clone()),
            clock,
            log,
        };
        w.fseventsd(OLD, START, SMALL);
        w.relaunch_as(OLD, NEW);
        w
    }

    fn watchdog(&self) -> Wd<'_> {
        let deps = Deps {
            launchd: self.launchd.clone(),
            restart_launchd: self.restart_launchd.clone(),
            procs: self.procs.clone(),
            signals: self.signals.clone(),
            search: self.search.clone(),
            clock: self.clock.clone(),
        };
        Watchdog::new(&self.cfg, deps, &self.stop, self.log.clone())
    }

    /// From now on launchd reports fseventsd as `raw`, which started at
    /// `start` and uses `footprint` bytes.
    fn fseventsd(&self, raw: i64, start: UtcMicros, footprint: u64) {
        self.launchd
            .replace(self.cfg.fseventsd_label, Ok(job_with_pid(Some(pid(raw)))));
        self.procs.set_snapshot(
            pid(raw),
            snapshot(footprint, start, 0, self.cfg.fseventsd_path),
        );
    }

    /// The next restart of `old` passes the identity check, then launchd
    /// reports `new`.
    fn relaunch_as(&self, old: i64, new: i64) {
        let label = self.cfg.fseventsd_label;
        self.restart_launchd
            .replace(label, Ok(job_with_pid(Some(pid(old)))));
        self.restart_launchd
            .push(label, Ok(job_with_pid(Some(pid(new)))));
    }

    /// The next search finds a warning from `raw` logged at `at`.
    fn warning(&self, raw: u32, at: UtcMicros) {
        self.search.push(Ok(found(vec![Match { pid: raw, at }])));
    }

    /// One tick, then a tick's worth of time passes.
    fn tick(&self, wd: &mut Wd<'_>) {
        wd.tick();
        self.clock.advance(TICK);
    }

    fn ticks(&self, wd: &mut Wd<'_>, n: usize) {
        for _ in 0..n {
            self.tick(wd);
        }
    }

    /// The log lines without their leading timestamps.
    fn events(&self) -> Vec<String> {
        self.log
            .lines()
            .iter()
            .map(|l| l.split_once(' ').expect("timestamped line").1.to_owned())
            .collect()
    }

    fn count(&self, line: &str) -> usize {
        self.events().iter().filter(|e| *e == line).count()
    }

    fn count_prefix(&self, prefix: &str) -> usize {
        self.events()
            .iter()
            .filter(|e| e.starts_with(prefix))
            .count()
    }

    fn terms(&self) -> Vec<(Pid, Sig)> {
        self.signals.sent_pairs()
    }

    fn startup_requests(&self) -> Vec<SearchRequest> {
        self.search
            .requests()
            .into_iter()
            .filter(|r| r.deadline == self.cfg.startup_deadline)
            .collect()
    }
}

fn since(t: UtcMicros, deadline: u64) -> SearchRequest {
    SearchRequest {
        window: Window::Since(t),
        deadline: secs(deadline),
        stop_given: true,
    }
}

fn restart_line(reason: &str, raw: i64, mib: &str) -> String {
    format!("INFO restart reason={reason} pid={raw} footprint_mib={mib}")
}

// ---- Trigger 2: size -------------------------------------------------

#[test]
fn size_two_readings_restarts() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    assert!(w.terms().is_empty(), "one reading is not enough");
    w.tick(&mut wd);
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count(&restart_line("size", OLD, "2048")), 1);
}

#[test]
fn size_one_reading_then_drop_resets() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    w.fseventsd(OLD, START, SMALL);
    w.tick(&mut wd);
    w.fseventsd(OLD, START, BIG);
    w.tick(&mut wd);
    assert!(w.terms().is_empty(), "the small reading reset the count");
    w.tick(&mut wd);
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
}

#[test]
fn size_counter_resets_on_target_change() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    w.fseventsd(NEW, START, BIG);
    w.relaunch_as(NEW, 999);
    w.tick(&mut wd);
    assert!(w.terms().is_empty(), "first reading of the new target");
    w.tick(&mut wd);
    assert_eq!(w.terms(), vec![(pid(NEW), Sig::Term)]);
}

#[test]
fn size_over_during_cooldown_logged_once_per_tick_then_acts() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 2); // restart at 60 s
    w.fseventsd(NEW, w.clock.wall(), BIG);
    w.relaunch_as(NEW, 999);
    // Readings at 120 s (first) and 180 s (second, candidate) .. 900 s.
    for tick_at in (120..=900).step_by(60) {
        let before = w.count_prefix("INFO deferred");
        w.tick(&mut wd);
        let expected = usize::from(tick_at >= 180);
        assert_eq!(
            w.count_prefix("INFO deferred") - before,
            expected,
            "at {tick_at}"
        );
    }
    assert_eq!(
        w.events()
            .iter()
            .find(|e| e.starts_with("INFO deferred"))
            .unwrap(),
        "INFO deferred trigger=size pid=5678 footprint_mib=2048 cooldown_left_s=780"
    );
    assert_eq!(w.terms().len(), 1);
    w.tick(&mut wd); // 960 s: 900 s after the first SIGTERM
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term), (pid(NEW), Sig::Term)]
    );
    assert_eq!(w.signals.sent()[1].at - w.signals.sent()[0].at, COOLDOWN);
}

// ---- Trigger 1: warning ----------------------------------------------

#[test]
fn warning_for_current_target_restarts() {
    let w = World::new();
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    assert_eq!(w.search.requests(), vec![since(START, 120)]);
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count(&restart_line("warning", OLD, "100")), 1);
}

#[test]
fn warning_before_start_is_stale() {
    let w = World::new();
    let at = plus(START, -1);
    w.warning(OLD as u32, at);
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 3);
    assert!(w.terms().is_empty());
    assert_eq!(
        w.events(),
        vec![format!(
            "INFO skip reason=stale pid=1234 at={} target_pid=1234",
            format_rfc3339(at)
        )]
    );
}

#[test]
fn warning_same_second_as_start_accepted() {
    let w = World::new();
    let start = UtcMicros(START.0 + 700_000);
    w.fseventsd(OLD, start, SMALL);
    w.warning(OLD as u32, UtcMicros(START.0 + 200_000));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
}

#[test]
fn warning_wrong_pid_ignored() {
    let w = World::new();
    let at = plus(WALL, -5);
    w.warning(999, at);
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 3);
    assert!(w.terms().is_empty());
    assert_eq!(
        w.events(),
        vec![format!(
            "INFO skip reason=stale pid=999 at={} target_pid=1234",
            format_rfc3339(at)
        )]
    );
}

// "Act once per target" is tested where SIGTERM is delivered: see
// sigterm_delivered_then_sigkill_fails_still_settles_the_warning. A
// SIGTERM that could not be sent settles nothing: see
// failed_sigterm_keeps_the_warning_pending_and_retries_after_cooldown.

#[test]
fn cooldown_defers_then_acts_when_over() {
    let w = World::new();
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd); // restart at t = 0
    w.fseventsd(NEW, WALL, SMALL);
    w.relaunch_as(NEW, 999);
    w.ticks(&mut wd, 4); // ticks at 60..240 s
    w.warning(NEW as u32, plus(w.clock.wall(), -10));
    w.tick(&mut wd); // 300 s: t + 5 min
    assert_eq!(
        w.events().last().unwrap(),
        "INFO deferred trigger=warning pid=5678 footprint_mib=100 cooldown_left_s=600"
    );
    w.ticks(&mut wd, 9); // up to 840 s: still deferred
    assert_eq!(w.terms().len(), 1);
    assert_eq!(w.count_prefix("INFO deferred trigger=warning"), 10);
    w.tick(&mut wd); // 900 s: t + 15 min
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term), (pid(NEW), Sig::Term)]
    );
    assert_eq!(w.signals.sent()[1].at, secs(900));
    assert_eq!(w.count(&restart_line("warning", NEW, "100")), 1);
}

#[test]
fn deferred_dropped_on_target_change() {
    let w = World::new();
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    w.fseventsd(NEW, WALL, SMALL);
    w.warning(NEW as u32, WALL);
    w.tick(&mut wd); // 60 s: deferred
    assert_eq!(w.count_prefix("INFO deferred trigger=warning pid=5678"), 1);
    w.fseventsd(777, plus(WALL, 30), SMALL);
    w.tick(&mut wd);
    assert_eq!(
        w.events().last().unwrap(),
        "INFO skip reason=target_changed dropped=warning pid=5678 new_pid=777"
    );
    w.ticks(&mut wd, 30); // well past the cooldown
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
}

#[test]
fn deferred_dropped_when_fseventsd_not_running() {
    let w = World::new();
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    w.fseventsd(NEW, WALL, SMALL);
    w.warning(NEW as u32, WALL);
    w.tick(&mut wd);
    w.launchd
        .replace(w.cfg.fseventsd_label, Ok(job_with_pid(None)));
    w.tick(&mut wd);
    assert!(
        w.events()
            .contains(&"INFO skip reason=target_changed dropped=warning pid=5678 new_pid=?".into())
    );
    w.fseventsd(NEW, WALL, SMALL);
    w.ticks(&mut wd, 30);
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
}

#[test]
fn target_change_resets_counter_and_drops_deferred() {
    let w = World::new();
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd); // restart OLD at 0 s
    w.fseventsd(NEW, WALL, BIG);
    w.warning(NEW as u32, WALL);
    w.tick(&mut wd); // 60 s: NEW reading 1, warning deferred
    w.tick(&mut wd); // 120 s: NEW reading 2, still deferred
    assert_eq!(w.count_prefix("INFO deferred trigger=warning pid=5678"), 2);

    // fseventsd relaunches on its own between ticks.
    w.fseventsd(777, plus(WALL, 60), BIG);
    let lines_before = w.events().len();
    w.tick(&mut wd); // 180 s: first reading of 777, nothing pending
    assert_eq!(
        w.events()[lines_before..],
        ["INFO skip reason=target_changed dropped=warning pid=5678 new_pid=777".to_owned()]
    );
    w.tick(&mut wd); // 240 s: second reading of 777 → size candidate
    assert_eq!(
        w.events().last().unwrap(),
        "INFO deferred trigger=size pid=777 footprint_mib=2048 cooldown_left_s=660"
    );
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
}

// ---- Transient errors keep per-target state ------------------------------

/// From now on launchd's `job` call fails (a transient error).
fn launchd_fails(w: &World) {
    w.launchd.replace(
        w.cfg.fseventsd_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
}

#[test]
fn deferred_warning_survives_launchd_error_and_acts_after_cooldown() {
    let w = World::new();
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd); // restart OLD at 0 s
    w.fseventsd(NEW, WALL, SMALL);
    w.relaunch_as(NEW, 999);
    w.ticks(&mut wd, 4); // 60..240 s
    w.warning(NEW as u32, plus(w.clock.wall(), -10));
    w.tick(&mut wd); // 300 s: deferred
    assert_eq!(w.count_prefix("INFO deferred trigger=warning pid=5678"), 1);
    launchd_fails(&w);
    w.tick(&mut wd); // 360 s: launchd fails
    w.fseventsd(NEW, WALL, SMALL); // the same target comes back
    w.ticks(&mut wd, 9); // 420..900 s
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term), (pid(NEW), Sig::Term)]
    );
    assert_eq!(w.signals.sent()[1].at, secs(900));
    assert_eq!(w.count(&restart_line("warning", NEW, "100")), 1);
    assert_eq!(w.count_prefix("INFO skip reason=target_changed"), 0);
}

#[test]
fn size_count_survives_launchd_error() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.tick(&mut wd); // reading 1
    launchd_fails(&w);
    w.tick(&mut wd); // no reading
    w.fseventsd(OLD, START, BIG);
    w.tick(&mut wd); // reading 2 for the same target
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count(&restart_line("size", OLD, "2048")), 1);
}

#[test]
fn size_count_survives_transient_start_error() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.tick(&mut wd); // reading 1
    w.procs.set_snapshot(
        pid(OLD),
        Snapshot {
            start: Err(OsError::Errno {
                op: "proc_pidinfo",
                errno: libc::EIO,
            }),
            ..snapshot(BIG, START, 0, PRODUCTION.fseventsd_path)
        },
    );
    w.tick(&mut wd); // start unreadable: no reading
    assert_eq!(
        w.events(),
        vec!["ERROR error what=start detail=\"proc_pidinfo failed: errno 5\""]
    );
    w.fseventsd(OLD, START, BIG);
    w.tick(&mut wd); // reading 2 for the same target
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
}

/// Makes the footprint read of the current target fail with EIO.
fn footprint_fails(w: &World) {
    w.procs.set_snapshot(
        pid(OLD),
        Snapshot {
            footprint: Err(OsError::Errno {
                op: "proc_pid_rusage",
                errno: libc::EIO,
            }),
            ..snapshot(BIG, START, 0, PRODUCTION.fseventsd_path)
        },
    );
}

#[test]
fn size_count_survives_footprint_error() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.tick(&mut wd); // reading 1
    footprint_fails(&w);
    w.tick(&mut wd); // footprint unreadable: not a reading
    w.fseventsd(OLD, START, BIG);
    w.tick(&mut wd); // reading 2 for the same target
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count_prefix("INFO restart reason=size"), 1);
}

#[test]
fn footprint_errors_never_trigger_alone() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.tick(&mut wd); // reading 1
    footprint_fails(&w);
    w.ticks(&mut wd, 4);
    assert!(w.terms().is_empty());
}

#[test]
fn deferred_warning_dropped_when_target_differs_after_error() {
    let w = World::new();
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd); // restart OLD at 0 s
    w.fseventsd(NEW, WALL, SMALL);
    w.warning(NEW as u32, WALL);
    w.tick(&mut wd); // 60 s: deferred
    assert_eq!(w.count_prefix("INFO deferred trigger=warning pid=5678"), 1);
    launchd_fails(&w);
    w.tick(&mut wd); // 120 s: launchd fails, nothing dropped
    assert_eq!(w.count_prefix("INFO skip reason=target_changed"), 0);
    w.fseventsd(777, plus(WALL, 30), SMALL);
    w.tick(&mut wd); // 180 s: a different target
    assert_eq!(
        w.events().last().unwrap(),
        "INFO skip reason=target_changed dropped=warning pid=5678 new_pid=777"
    );
    w.ticks(&mut wd, 30); // well past the cooldown
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
}

// ---- Gates -------------------------------------------------------------

#[test]
fn min_age_blocks_young_process() {
    let w = World::new();
    w.fseventsd(OLD, plus(WALL, -5), BIG);
    let mut wd = w.watchdog();
    wd.tick();
    w.clock.advance(secs(10));
    wd.tick();
    assert!(w.terms().is_empty());
    assert_eq!(
        w.events(),
        vec!["INFO skip reason=min_age trigger=size pid=1234 age_s=15"]
    );
}

#[test]
fn warning_survives_min_age_and_acts_when_old_enough() {
    let w = World::new();
    w.fseventsd(OLD, plus(WALL, -10), SMALL);
    w.warning(OLD as u32, plus(WALL, -5));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    assert_eq!(
        w.events(),
        vec!["INFO skip reason=min_age trigger=warning pid=1234 age_s=10"]
    );
    w.tick(&mut wd);
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count(&restart_line("warning", OLD, "100")), 1);
}

#[test]
fn warning_survives_aborted_identity_and_acts_next_tick() {
    let w = World::new();
    // At the first attempt launchd already reports another pid.
    w.restart_launchd
        .replace(w.cfg.fseventsd_label, Ok(job_with_pid(Some(pid(4321)))));
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    assert!(w.terms().is_empty());
    assert_eq!(w.count_prefix("WARN skip reason=identity"), 1);
    w.relaunch_as(OLD, NEW);
    w.tick(&mut wd);
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.signals.sent()[0].at, TICK);
}

#[test]
fn aborted_identity_starts_no_cooldown() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    w.restart_launchd
        .replace(w.cfg.fseventsd_label, Ok(job_with_pid(Some(pid(4321)))));
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 2); // candidate at 60 s, identity aborts
    assert!(w.terms().is_empty());
    w.relaunch_as(OLD, NEW);
    w.tick(&mut wd); // 120 s: no 15-minute wait
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count_prefix("INFO deferred"), 0);
}

#[test]
fn stop_before_restart_abandons() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    w.stop.store(true, Ordering::SeqCst);
    w.tick(&mut wd);
    assert!(w.terms().is_empty());
    assert!(w.restart_launchd.calls().is_empty(), "restart not entered");
    assert_eq!(w.count_prefix("INFO restart"), 0);
}

// ---- Rate warning ------------------------------------------------------

/// Runs ticks until `restarts` SIGTERMs were sent. After each restart
/// the next fseventsd appears: healthy for its first `healthy_ticks`
/// ticks, bloated from then on.
fn run_restarts(w: &World, wd: &mut Wd<'_>, restarts: usize, healthy_ticks: usize) {
    let mut current = OLD;
    let mut born_tick = 0;
    let mut born_at = START;
    let mut tick = 0;
    w.fseventsd(OLD, START, SMALL);
    w.relaunch_as(OLD, OLD + 1);
    while w.terms().len() < restarts {
        if tick == born_tick + healthy_ticks {
            w.fseventsd(current, born_at, BIG);
        }
        let before = w.terms().len();
        wd.tick();
        if w.terms().len() > before {
            current += 1;
            born_tick = tick + 1;
            born_at = w.clock.wall();
            w.fseventsd(current, born_at, SMALL);
            w.relaunch_as(current, current + 1);
        }
        w.clock.advance(TICK);
        tick += 1;
        assert!(tick < 1000, "runaway test");
    }
}

#[test]
fn rate_warn_after_five_in_two_hours() {
    let w = World::new();
    let mut wd = w.watchdog();
    run_restarts(&w, &mut wd, 5, 0);
    let sent: Vec<Duration> = w.signals.sent().iter().map(|s| s.at).collect();
    assert_eq!(
        sent,
        vec![secs(60), secs(960), secs(1860), secs(2760), secs(3660)]
    );
    let events = w.events();
    let rate = format!("WARN rate restarts=5 window_s=7200 hint=\"{RATE_HINT}\"");
    assert_eq!(events.last().unwrap(), &rate, "logged right after the 5th");
    assert_eq!(w.count_prefix("WARN rate"), 1, "not after the 4th");
}

#[test]
fn no_rate_warn_when_five_restarts_span_over_two_hours() {
    let w = World::new();
    let mut wd = w.watchdog();
    // 31 ticks between restarts: 4 gaps of 1860 s = 7440 s > 7200 s.
    run_restarts(&w, &mut wd, 5, 29);
    let sent: Vec<Duration> = w.signals.sent().iter().map(|s| s.at).collect();
    assert_eq!(sent[4] - sent[0], secs(7440));
    assert_eq!(w.count_prefix("WARN rate"), 0);
}

// ---- Search windows and the startup search -----------------------------

#[test]
fn window_never_before_target_start() {
    let w = World::new();
    let start = plus(WALL, -100);
    w.fseventsd(OLD, start, SMALL);
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 2);
    // Without the bound the poll would reach back to WALL - 240 s.
    assert_eq!(
        w.search.requests(),
        vec![since(start, 120), since(start, 60)]
    );
}

#[test]
fn window_widens_after_failed_search() {
    let w = World::new();
    let failure = OsError::Exit {
        cmd: "log",
        code: 1,
        stderr: "boom".into(),
    };
    w.search.push(Ok(found(Vec::new()))); // startup, tick 0
    w.search.push(Ok(found(Vec::new()))); // poll, tick 1 (WALL + 60)
    w.search.push(Err(failure.clone())); // poll, tick 3
    w.search.push(Err(failure)); // poll, tick 5
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 10);
    assert_eq!(
        w.search.windows(),
        vec![
            Window::Since(START),
            Window::Since(plus(WALL, -240)), // the 5-minute minimum
            Window::Since(plus(WALL, -120)),
            Window::Since(WALL), // last success (WALL + 60) - 60 s overlap
            Window::Since(WALL),
            Window::Since(plus(WALL, 240)), // after the success at WALL + 420
        ]
    );
    assert_eq!(
        w.events(),
        vec![
            "ERROR error what=search detail=\"log exited with code 1: boom\"",
            "INFO status recovered=search",
        ]
    );
}

#[test]
fn startup_search_timeout_does_not_block_poll() {
    let w = World::new();
    w.search.push(Err(log_timeout()));
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 4);
    assert_eq!(
        w.search.requests(),
        vec![
            since(START, 120),
            since(plus(WALL, -240), 60),
            since(plus(WALL, -120), 60),
        ]
    );
    assert_eq!(
        w.events(),
        vec![format!(
            "ERROR error what=startup_search detail=\"/usr/bin/log timed out\" hint=\"{TIMEOUT_HINT}\""
        )]
    );
}

#[test]
fn startup_retry_after_600s() {
    let w = World::new();
    w.search.push(Err(log_timeout()));
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 10); // ticks at 0..540 s
    assert_eq!(w.startup_requests(), vec![since(START, 120)]);
    assert_eq!(w.search.requests().len(), 6, "startup + 5 polls");
    w.tick(&mut wd); // 600 s
    assert_eq!(
        w.startup_requests(),
        vec![since(START, 120), since(START, 120)]
    );
    assert!(
        w.events()
            .contains(&"INFO status recovered=startup_search".into())
    );
    w.ticks(&mut wd, 20);
    assert_eq!(w.startup_requests().len(), 2, "done after a success");
}

#[test]
fn startup_search_dropped_on_target_change() {
    let w = World::new();
    w.search.push(Err(log_timeout()));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    let new_start = plus(WALL, 30);
    w.fseventsd(NEW, new_start, SMALL);
    w.ticks(&mut wd, 25);
    assert_eq!(w.startup_requests(), vec![since(START, 120)]);
    assert!(
        !w.search
            .requests()
            .iter()
            .any(|r| r.deadline == secs(120) && r.window == Window::Since(new_start))
    );
}

// ---- Errors and status ---------------------------------------------------

#[test]
fn launchd_error_skips_tick() {
    let w = World::new();
    w.launchd.replace(
        w.cfg.fseventsd_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 2);
    assert_eq!(
        w.events(),
        vec![format!(
            "ERROR error what=launchd detail=\"/bin/launchctl timed out\" hint=\"{TIMEOUT_HINT}\""
        )]
    );
    assert_eq!(w.procs.snapshot_calls(), 0);
    assert!(w.search.requests().is_empty());
    assert!(w.terms().is_empty());
}

#[test]
fn launchd_none_logs_skip_with_relaunch_hint() {
    let w = World::new();
    w.launchd
        .replace(w.cfg.fseventsd_label, Ok(job_with_pid(None)));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    assert_eq!(
        w.events(),
        vec![format!(
            "INFO skip reason=not_running hint=\"{RELAUNCH_HINT}\""
        )]
    );
    assert!(w.search.requests().is_empty());
}

#[test]
fn repeated_error_logged_once_then_counted_then_recovered() {
    let w = World::new();
    let error = |stderr: &str| OsError::Exit {
        cmd: "launchctl",
        code: 113,
        stderr: stderr.into(),
    };
    w.launchd
        .replace(w.cfg.fseventsd_label, Err(error("Could not find service")));
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 3);
    w.launchd
        .replace(w.cfg.fseventsd_label, Err(error("something else")));
    w.tick(&mut wd);
    w.fseventsd(OLD, START, SMALL);
    w.tick(&mut wd);
    assert_eq!(
        w.events(),
        vec![
            "ERROR error what=launchd detail=\"launchctl exited with code 113: Could not find service\"",
            "ERROR error what=launchd detail=\"launchctl exited with code 113: something else\"",
            "INFO status recovered=launchd",
        ]
    );
    w.ticks(&mut wd, 56); // up to 3600 s
    assert_eq!(
        w.events().last().unwrap(),
        "INFO status pid=1234 footprint_mib=100 age_s=7200 repeats=2"
    );
}

#[test]
fn hourly_status_line() {
    let w = World::new();
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 60); // 0..3540 s
    assert_eq!(w.count_prefix("INFO status"), 0);
    w.tick(&mut wd); // 3600 s
    assert_eq!(
        w.events(),
        vec!["INFO status pid=1234 footprint_mib=100 age_s=7200 repeats=0"]
    );
    w.launchd
        .replace(w.cfg.fseventsd_label, Ok(job_with_pid(None)));
    w.ticks(&mut wd, 60); // up to 7200 s
    assert_eq!(
        w.events().last().unwrap(),
        "INFO status pid=? footprint_mib=? age_s=? repeats=0"
    );
    assert_eq!(w.count_prefix("INFO status pid="), 2);
}

#[test]
fn footprint_eperm_first_tick_logs_root_hint() {
    let w = World::new();
    w.procs.set_snapshot(
        pid(OLD),
        Snapshot {
            footprint: Err(OsError::Errno {
                op: "proc_pid_rusage",
                errno: libc::EPERM,
            }),
            ..snapshot(0, START, 0, PRODUCTION.fseventsd_path)
        },
    );
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 3);
    assert_eq!(
        w.events(),
        vec![format!(
            "ERROR error what=footprint detail=\"proc_pid_rusage failed: errno 1\" hint=\"{ROOT_HINT}\""
        )]
    );
    assert_eq!(
        w.search.requests().len(),
        2,
        "the warning trigger still runs"
    );
}

#[test]
fn start_eperm_no_target_logs_root_hint_once() {
    let w = World::new();
    let eperm = || OsError::Errno {
        op: "proc_pidinfo",
        errno: libc::EPERM,
    };
    w.procs.set_snapshot(
        pid(OLD),
        Snapshot {
            footprint: Err(eperm()),
            start: Err(eperm()),
            uid: Err(eperm()),
            exe_path: Err(eperm()),
        },
    );
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 4);
    assert_eq!(
        w.events(),
        vec![format!(
            "ERROR error what=start detail=\"proc_pidinfo failed: errno 1\" hint=\"{ROOT_HINT}\""
        )]
    );
    assert!(w.search.requests().is_empty());
    assert!(w.terms().is_empty());
}

#[test]
fn long_error_detail_is_bounded() {
    let w = World::new();
    w.launchd.replace(
        w.cfg.fseventsd_label,
        Err(OsError::Exit {
            cmd: "launchctl",
            code: 1,
            stderr: "x".repeat(2000),
        }),
    );
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    let line = parse_line(&w.log.lines()[0]).unwrap();
    let detail = &line.fields.iter().find(|(k, _)| k == "detail").unwrap().1;
    assert_eq!(detail.len(), 515);
    assert!(detail.starts_with("launchctl exited with code 1: xxx"));
    assert!(detail.ends_with("x..."));
}

// ---- The loop ----------------------------------------------------------

#[test]
fn start_line_has_version_and_config() {
    let w = World::new();
    w.stop.store(true, Ordering::SeqCst);
    let mut wd = w.watchdog();
    assert_eq!(wd.run(), 0);
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        w.log.lines(),
        vec![
            format!(
                "{} INFO start version={version} label=com.apple.fseventsd tick_s=60 \
                 poll_every_ticks=2 threshold_mib=1024 readings=2 cooldown_s=900 min_age_s=60",
                format_rfc3339(WALL)
            ),
            format!("{} INFO stop", format_rfc3339(WALL)),
        ]
    );
    assert!(w.launchd.calls().is_empty(), "no tick after stop");
}

#[test]
fn run_writes_start_and_stop_and_returns_0() {
    let w = World::new();
    w.clock.set_stop_at(secs(150), w.stop.clone());
    let mut wd = w.watchdog();
    assert_eq!(wd.run(), 0);
    assert_eq!(w.launchd.calls().len(), 3, "ticks at 0, 60 and 120 s");
    assert_eq!(w.clock.sleep_lengths(), vec![TICK; 3]);
    let events = w.events();
    assert!(events.first().unwrap().starts_with("INFO start "));
    assert_eq!(events.last().unwrap(), "INFO stop");
    assert_eq!(events.len(), 2);
}

#[test]
fn slow_tick_does_not_burst() {
    let w = World::new();
    // Every search takes 150 s, longer than a tick.
    w.search.set_advance_per_call(secs(150));
    w.clock.set_stop_at(secs(400), w.stop.clone());
    let mut wd = w.watchdog();
    assert_eq!(wd.run(), 0);
    // Tick 0 ends at 150 s and tick 1 (at 210 s) at 360 s: each time the
    // loop waits a full tick instead of catching up.
    assert_eq!(w.launchd.calls().len(), 2);
    assert_eq!(w.clock.sleep_lengths(), vec![TICK, TICK]);
}

#[test]
fn wake_from_sleep_runs_one_tick_and_bounds_window() {
    let w = World::new();
    // The machine sleeps 6 h during the first wait; monotonic time
    // (like macOS's) does not count the sleep. fseventsd was relaunched
    // while it slept.
    w.clock.jump_wall_at(secs(60), secs(6 * 3600));
    let new_start = plus(WALL, 6 * 3600);
    w.launchd
        .push(w.cfg.fseventsd_label, Ok(job_with_pid(Some(pid(NEW)))));
    w.procs.set_snapshot(
        pid(NEW),
        snapshot(SMALL, new_start, 0, PRODUCTION.fseventsd_path),
    );
    w.clock.set_stop_at(secs(150), w.stop.clone());
    let mut wd = w.watchdog();
    assert_eq!(wd.run(), 0);
    assert_eq!(
        w.launchd.calls().len(),
        3,
        "one tick per interval, no burst"
    );
    assert_eq!(w.clock.sleep_lengths(), vec![TICK; 3]);
    // The poll after waking starts at the new fseventsd's start, not at
    // the last success 6 hours earlier.
    assert_eq!(
        w.search.requests(),
        vec![since(START, 120), since(new_start, 60)]
    );
}

#[test]
fn stop_during_search_logs_stop_without_timeout_error() {
    let w = World::new();
    w.search.set_advance_per_call(secs(30));
    w.search.push(Err(log_timeout()));
    w.clock.set_stop_at(secs(10), w.stop.clone());
    let mut wd = w.watchdog();
    assert_eq!(wd.run(), 0);
    let events = w.events();
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(events[0].starts_with("INFO start "));
    assert_eq!(events[1], "INFO stop");
}

#[test]
fn stop_during_restart_completes_sequence() {
    let w = World::new();
    // fseventsd ignores SIGTERM and SIGKILL alike (for the fake).
    w.procs.set_alive(pid(OLD), true);
    let label = w.cfg.fseventsd_label;
    w.restart_launchd
        .replace(label, Ok(job_with_pid(Some(pid(OLD)))));
    w.restart_launchd
        .push(label, Ok(job_with_pid(Some(pid(OLD)))));
    w.restart_launchd
        .push(label, Ok(job_with_pid(Some(pid(NEW)))));
    w.warning(OLD as u32, plus(WALL, -10));
    // Stop is requested 1 s after SIGTERM.
    w.clock.set_stop_at(secs(1), w.stop.clone());
    let mut wd = w.watchdog();
    assert_eq!(wd.run(), 0);
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term), (pid(OLD), Sig::Kill)]
    );
    let events = w.events();
    assert!(
        events[events.len() - 2].starts_with("INFO restarted new_pid=5678 "),
        "{events:?}"
    );
    assert_eq!(events.last().unwrap(), "INFO stop");
    assert_eq!(w.launchd.calls().len(), 1, "no tick after the stop");
}

#[test]
fn stop_during_identity_check_abandons_the_restart() {
    let w = World::new();
    w.warning(OLD as u32, plus(WALL, -10));
    // The restart's first launchctl call takes 1 s and ignores the stop
    // flag (as in production); the stop request arrives while it runs.
    w.restart_launchd.set_advance_per_call(secs(1));
    w.clock.set_stop_at(secs(1), w.stop.clone());
    let mut wd = w.watchdog();

    assert_eq!(wd.run(), 0);

    assert_eq!(
        w.restart_launchd.calls().len(),
        1,
        "the restart had begun: its identity check ran, and nothing after it"
    );
    assert_eq!(w.terms(), vec![], "fseventsd must not be signalled");
    assert_eq!(w.count_prefix("INFO restart "), 0, "{:?}", w.events());
    let events = w.events();
    assert_eq!(events.len(), 2, "start and stop only: {events:?}");
    assert!(events[0].starts_with("INFO start "), "{events:?}");
    assert_eq!(events[1], "INFO stop");
    assert_eq!(w.launchd.calls().len(), 1, "no tick after the stop");
}

// ---- Only a real high reading acts on the size trigger -------------------

/// Makes the footprint read of `raw` (started at `start`) fail with EIO.
fn footprint_fails_for(w: &World, raw: i64, start: UtcMicros) {
    w.procs.set_snapshot(
        pid(raw),
        Snapshot {
            footprint: Err(OsError::Errno {
                op: "proc_pid_rusage",
                errno: libc::EIO,
            }),
            ..snapshot(BIG, start, 0, PRODUCTION.fseventsd_path)
        },
    );
}

/// `OLD` is restarted for size at 60 s. `NEW` (started at the returned
/// time) then reads high on every tick of the cooldown, 120 s to 900 s:
/// its count is well over two, and every one of those ticks is deferred.
/// The next tick, at 960 s, is the first one after the cooldown.
fn two_highs_during_cooldown(w: &World, wd: &mut Wd<'_>) -> UtcMicros {
    w.fseventsd(OLD, START, BIG);
    w.ticks(wd, 2); // restart at 60 s
    let new_start = w.clock.wall();
    w.fseventsd(NEW, new_start, BIG);
    w.relaunch_as(NEW, 999);
    w.ticks(wd, 14); // 120..900 s
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count_prefix("INFO deferred trigger=size pid=5678"), 13);
    assert_eq!(w.clock.monotonic(), secs(960));
    new_start
}

#[test]
fn size_highs_during_cooldown_then_failed_read_after_it_do_not_restart() {
    let w = World::new();
    let mut wd = w.watchdog();
    let new_start = two_highs_during_cooldown(&w, &mut wd);
    // The cooldown is over, but this tick's read fails: nobody knows
    // whether the footprint is still high.
    footprint_fails_for(&w, NEW, new_start);
    let restart_calls = w.restart_launchd.calls().len();
    w.tick(&mut wd); // 960 s
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term)],
        "no restart without a successful high reading on this tick"
    );
    w.ticks(&mut wd, 5); // and none on later failed reads either
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count_prefix("INFO restart reason=size pid=5678"), 0);
    assert_eq!(
        w.restart_launchd.calls().len(),
        restart_calls,
        "the restart sequence must not even be entered"
    );
}

#[test]
fn size_count_kept_across_the_failed_read_so_the_next_high_read_restarts() {
    let w = World::new();
    let mut wd = w.watchdog();
    let new_start = two_highs_during_cooldown(&w, &mut wd);
    footprint_fails_for(&w, NEW, new_start);
    w.tick(&mut wd); // 960 s: failed read, no restart
    assert_eq!(w.terms().len(), 1);
    // One valid high read is enough: the failed read did not reset the
    // count (user decision "A").
    w.fseventsd(NEW, new_start, BIG);
    w.tick(&mut wd); // 1020 s
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term), (pid(NEW), Sig::Term)]
    );
    assert_eq!(w.signals.sent()[1].at, secs(1020));
    assert_eq!(w.count(&restart_line("size", NEW, "2048")), 1);
}

#[test]
fn failed_read_during_cooldown_is_not_logged_as_a_deferred_size_reading() {
    let w = World::new();
    w.fseventsd(OLD, START, BIG);
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 2); // restart at 60 s
    let new_start = w.clock.wall();
    w.fseventsd(NEW, new_start, BIG);
    w.relaunch_as(NEW, 999);
    w.ticks(&mut wd, 2); // 120, 180 s: two highs, the second deferred
    assert_eq!(w.count_prefix("INFO deferred trigger=size"), 1);
    footprint_fails_for(&w, NEW, new_start);
    w.tick(&mut wd); // 240 s: not a reading
    assert_eq!(w.count_prefix("INFO deferred trigger=size"), 1);
    assert_eq!(w.count_prefix("INFO deferred"), 1);
}

#[test]
fn pending_warning_restarts_while_the_footprint_is_unknown() {
    let w = World::new();
    footprint_fails_for(&w, OLD, START);
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);
    assert_eq!(w.count(&restart_line("warning", OLD, "?")), 1);
}

#[test]
fn deferred_warning_acts_after_cooldown_while_the_footprint_is_unknown() {
    let w = World::new();
    let mut wd = w.watchdog();
    let new_start = two_highs_during_cooldown(&w, &mut wd);
    footprint_fails_for(&w, NEW, new_start);
    w.warning(NEW as u32, plus(w.clock.wall(), -10));
    w.tick(&mut wd); // 960 s: no poll on this tick, and no reading
    assert_eq!(w.terms().len(), 1);
    w.tick(&mut wd); // 1020 s: the poll finds the warning; it needs no footprint
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term), (pid(NEW), Sig::Term)]
    );
    assert_eq!(w.signals.sent()[1].at, secs(1020));
    assert_eq!(w.count(&restart_line("warning", NEW, "?")), 1);
}

// ---- Only a delivered SIGTERM settles the warning ------------------------

/// From now on every SIGTERM is refused, and (as nothing was delivered)
/// launchd keeps reporting `OLD` as its instance.
fn sigterm_refused(w: &World) {
    w.restart_launchd
        .replace(w.cfg.fseventsd_label, Ok(job_with_pid(Some(pid(OLD)))));
    w.signals.fail_on(
        Sig::Term,
        OsError::Errno {
            op: "kill",
            errno: libc::EPERM,
        },
    );
}

#[test]
fn failed_sigterm_keeps_the_warning_pending_and_retries_after_cooldown() {
    let w = World::new();
    sigterm_refused(&w);
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.tick(&mut wd); // 0 s: the attempt; SIGTERM is not delivered
    assert_eq!(w.terms(), vec![(pid(OLD), Sig::Term)]);

    // The attempt still starts the cooldown: nothing for 15 minutes,
    // and the warning shows as deferred on every tick of it.
    w.ticks(&mut wd, 14); // 60..840 s
    assert_eq!(w.terms().len(), 1, "cooldown holds after a failed send");
    assert_eq!(
        w.count_prefix("INFO deferred trigger=warning pid=1234"),
        14,
        "the warning is still pending"
    );

    // No new warning is logged, yet the pending one is acted on again.
    w.tick(&mut wd); // 900 s
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term), (pid(OLD), Sig::Term)]
    );
    assert_eq!(w.signals.sent()[1].at, secs(900));
    assert_eq!(w.count(&restart_line("warning", OLD, "100")), 2);
    assert_eq!(w.count_prefix("INFO skip reason=already_acted"), 0);
}

#[test]
fn failed_sigterm_does_not_mark_the_target_as_acted_on() {
    let w = World::new();
    sigterm_refused(&w);
    let first = plus(WALL, -10);
    w.warning(OLD as u32, first);
    let mut wd = w.watchdog();
    w.tick(&mut wd); // 0 s: failed attempt
    // The overlapping poll sees the same record again: it is not
    // "already acted on", because nothing was delivered.
    w.warning(OLD as u32, first);
    w.ticks(&mut wd, 3);
    assert_eq!(w.count_prefix("INFO skip reason=already_acted"), 0);
}

#[test]
fn failed_sigterms_count_toward_the_rate_warning() {
    let w = World::new();
    sigterm_refused(&w);
    w.warning(OLD as u32, plus(WALL, -10));
    let mut wd = w.watchdog();
    w.ticks(&mut wd, 61); // 0..3600 s: attempts at 0, 900, 1800, 2700, 3600
    let sent: Vec<Duration> = w.signals.sent().iter().map(|s| s.at).collect();
    assert_eq!(
        sent,
        vec![secs(0), secs(900), secs(1800), secs(2700), secs(3600)]
    );
    assert_eq!(
        w.count(&format!(
            "WARN rate restarts=5 window_s=7200 hint=\"{RATE_HINT}\""
        )),
        1
    );
}

#[test]
fn sigterm_delivered_then_sigkill_fails_still_settles_the_warning() {
    let w = World::new();
    // fseventsd ignores SIGTERM and stays launchd's instance, so both
    // identity checks pass; then SIGKILL is refused.
    w.restart_launchd
        .replace(w.cfg.fseventsd_label, Ok(job_with_pid(Some(pid(OLD)))));
    w.procs.set_alive(pid(OLD), true);
    w.signals.fail_on(
        Sig::Kill,
        OsError::Errno {
            op: "kill",
            errno: libc::EPERM,
        },
    );
    let first = plus(WALL, -10);
    w.warning(OLD as u32, first);
    let mut wd = w.watchdog();
    w.tick(&mut wd);
    assert_eq!(
        w.terms(),
        vec![(pid(OLD), Sig::Term), (pid(OLD), Sig::Kill)]
    );

    // SIGTERM was delivered, so the warning is settled: the same record
    // seen again, and new ones after the cooldown, are not acted on.
    w.warning(OLD as u32, first);
    w.ticks(&mut wd, 20);
    w.warning(OLD as u32, w.clock.wall());
    w.ticks(&mut wd, 2);
    assert_eq!(w.terms().len(), 2, "no second attempt");
    assert_eq!(w.count_prefix("INFO deferred"), 0, "nothing left pending");
    assert_eq!(
        w.count(&format!(
            "INFO skip reason=already_acted pid=1234 at={}",
            format_rfc3339(first)
        )),
        1
    );
    assert_eq!(w.count_prefix("INFO skip reason=already_acted"), 2);
}
