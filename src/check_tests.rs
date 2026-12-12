use super::*;
use crate::config::{CHECK_WARNING_WINDOW, PRODUCTION};
use crate::logline::{Event, Level, LogLine};
use crate::tests::fakes::{
    FakeClock, FakeLaunchd, FakeLogSearch, FakeProcs, SharedLog, found, job_with_pid, pid, snapshot,
};
use crate::traits::{JobState, Match, SearchResult, Snapshot};
use crate::types::{OsError, UtcMicros};
use std::time::Duration;

/// "Now" for every test: 2027-01-15 08:00:00 UTC.
const WALL: UtcMicros = UtcMicros(1_800_000_000_000_000);
const SEC: i64 = 1_000_000;
/// fseventsd started 3 h 25 min before `WALL`: 04:35:00 UTC.
const START: UtcMicros = UtcMicros(WALL.0 - 12_300 * SEC);
const F1: &str = PRODUCTION.fseventsd_path;
const WATCHDOG_PID: i64 = 400;
const FSEVENTSD_PID: i64 = 1234;
const MIB: u64 = 1 << 20;

const LOGIN_ITEMS_HINT: &str =
    "turn it on in System Settings → General → Login Items & Extensions, or reinstall";

fn at(seconds_ago: i64) -> UtcMicros {
    UtcMicros(WALL.0 - seconds_ago * SEC)
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A restart line as the daemon writes it, `seconds_ago` before `WALL`.
fn restart_line(seconds_ago: i64, reason: &str) -> String {
    LogLine::new(at(seconds_ago), Level::Info, Event::Restart)
        .kv("reason", reason)
        .kv("pid", 1111)
        .kv("footprint_mib", 2048)
        .render()
}

/// A status line, `seconds_ago` before `WALL`.
fn status_line(seconds_ago: i64) -> String {
    LogLine::new(at(seconds_ago), Level::Info, Event::Status)
        .kv("pid", FSEVENTSD_PID)
        .render()
}

/// A healthy log: status 10 min ago, restart 5 min ago.
fn healthy_log() -> String {
    format!("{}\n{}\n", status_line(600), restart_line(300, "warning"))
}

fn watchdog_job() -> JobState {
    JobState {
        loaded: true,
        pid: Some(pid(WATCHDOG_PID)),
        last_exit: Some("0".to_owned()),
        raw: vec![
            "state = running".to_owned(),
            format!("pid = {WATCHDOG_PID}"),
            "last exit code = 0".to_owned(),
        ],
    }
}

fn log_timeout() -> OsError {
    OsError::Timeout {
        cmd: "/usr/bin/log",
    }
}

fn eperm() -> OsError {
    OsError::Errno {
        op: "proc_pid_rusage",
        errno: libc::EPERM,
    }
}

/// The fakes for one `--check` run, set up for a healthy machine.
struct Env {
    clock: FakeClock,
    launchd: FakeLaunchd,
    procs: FakeProcs,
    search: FakeLogSearch,
    out: SharedLog,
}

impl Env {
    fn healthy() -> Env {
        let clock = FakeClock::new(WALL);
        let launchd = FakeLaunchd::new(clock.clone());
        launchd.push(PRODUCTION.own_label, Ok(watchdog_job()));
        launchd.push(
            PRODUCTION.fseventsd_label,
            Ok(job_with_pid(Some(pid(FSEVENTSD_PID)))),
        );
        let procs = FakeProcs::new();
        procs.set_snapshot(pid(FSEVENTSD_PID), snapshot(100 * MIB, START, 0, F1));
        let search = FakeLogSearch::new(clock.clone());
        Env {
            clock,
            launchd,
            procs,
            search,
            out: SharedLog::new(),
        }
    }

    fn run(&self, log_text: Result<String, OsError>, verbose: bool) -> i32 {
        let deps = CheckDeps {
            launchd: &self.launchd,
            procs: &self.procs,
            search: &self.search,
            clock: &self.clock,
        };
        let mut out = self.out.clone();
        check(&PRODUCTION, &deps, log_text, verbose, &mut out)
    }

    fn run_healthy_log(&self) -> i32 {
        self.run(Ok(healthy_log()), false)
    }

    fn lines(&self) -> Vec<String> {
        self.out.lines()
    }

    /// The line that starts with `prefix` (a sub-check name and colon).
    fn line(&self, prefix: &str) -> String {
        self.lines()
            .into_iter()
            .find(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("no line starting {prefix:?} in:\n{}", self.out.text()))
    }

    fn set_snapshot(&self, snap: Snapshot) {
        self.procs.set_snapshot(pid(FSEVENTSD_PID), snap);
    }
}

/// Asserts the report has all six sub-check lines, in order.
fn assert_six_lines(env: &Env) {
    let names = [
        "watchdog job:",
        "watchdog log:",
        "fseventsd:",
        "footprint:",
        "warning:",
        "last restart:",
    ];
    let mut from = 0;
    let lines = env.lines();
    for name in names {
        let found = lines[from..]
            .iter()
            .position(|l| l.starts_with(name))
            .unwrap_or_else(|| panic!("missing {name:?} in:\n{}", env.out.text()));
        from += found + 1;
    }
}

fn assert_failed(env: &Env, code: i32, line_prefix: &str, problems: &str) {
    assert_eq!(code, 1, "{}", env.out.text());
    assert!(
        env.line(line_prefix).ends_with("[FAIL]"),
        "{}",
        env.out.text()
    );
    assert_eq!(
        env.lines().last().unwrap(),
        &format!("PROBLEMS: {problems}")
    );
    assert_six_lines(env);
}

#[test]
fn all_ok_exit_0() {
    let env = Env::healthy();
    let code = env.run_healthy_log();
    let expected = "\
watchdog job: running pid=400 last_exit=0  [OK]
watchdog log: newest line 0h5m ago  [OK]
fseventsd:    pid=1234 age=3h25m  [OK]
footprint:    100 MiB  [OK]
    searching the log (up to 60 s)...
warning:      none in the last 10 min  [OK]
last restart: 2027-01-15T07:55:00Z reason=warning cooldown_left≈10m (from log; an estimate)  [OK]
OK
";
    assert_eq!(env.out.text(), expected);
    assert_eq!(code, 0);
}

#[test]
fn each_line_is_flushed_as_soon_as_it_is_written() {
    let env = Env::healthy();
    env.run_healthy_log();
    let mut end = 0;
    let mut line_ends = Vec::new();
    for line in env.lines() {
        end += line.len() + 1;
        line_ends.push(end);
    }
    // Every line, including the progress line, ends at a flush.
    assert_eq!(env.out.flush_points(), line_ends);
}

#[test]
fn warning_search_uses_the_check_window_and_log_deadline() {
    let env = Env::healthy();
    env.run_healthy_log();
    let requests = env.search.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].window, Window::Last(secs(600)));
    assert_eq!(requests[0].deadline, PRODUCTION.log_deadline);
    assert!(!requests[0].stop_given);
}

#[test]
fn warning_window_matches_the_config_text() {
    assert_eq!(
        format!("{}m", WARNING_LAST.as_secs() / 60),
        CHECK_WARNING_WINDOW
    );
    assert_eq!(WARNING_LAST.as_secs() % 60, 0);
}

#[test]
fn progress_line_comes_before_the_warning_line_even_on_error() {
    let env = Env::healthy();
    env.search.push(Err(log_timeout()));
    env.run_healthy_log();
    let lines = env.lines();
    let progress = lines
        .iter()
        .position(|l| l == "    searching the log (up to 60 s)...")
        .unwrap();
    assert!(lines[progress + 1].starts_with("warning:"));
}

#[test]
fn nothing_is_signalled_and_only_read_calls_are_made() {
    let env = Env::healthy();
    env.run_healthy_log();
    // check() has no Signals dependency at all; this pins the reads.
    assert_eq!(
        env.launchd.calls(),
        vec![PRODUCTION.own_label, PRODUCTION.fseventsd_label]
    );
}

// ---- watchdog job ----

#[test]
fn watchdog_job_not_loaded_fails() {
    let env = Env::healthy();
    env.launchd.replace(
        PRODUCTION.own_label,
        Ok(JobState {
            loaded: false,
            pid: None,
            last_exit: None,
            raw: Vec::new(),
        }),
    );
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("watchdog job:"),
        "watchdog job: not loaded  [FAIL]"
    );
    assert!(
        env.lines()
            .contains(&format!("    hint: {LOGIN_ITEMS_HINT}"))
    );
    assert_failed(&env, code, "watchdog job:", "watchdog job");
}

#[test]
fn watchdog_job_without_pid_fails() {
    let env = Env::healthy();
    let mut job = watchdog_job();
    job.pid = None;
    env.launchd.replace(PRODUCTION.own_label, Ok(job));
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("watchdog job:"),
        "watchdog job: loaded but not running last_exit=0  [FAIL]"
    );
    assert!(
        env.lines()
            .contains(&format!("    hint: {LOGIN_ITEMS_HINT}"))
    );
    assert_failed(&env, code, "watchdog job:", "watchdog job");
}

#[test]
fn watchdog_job_without_pid_or_exit_status_says_none() {
    let env = Env::healthy();
    let mut job = watchdog_job();
    job.pid = None;
    job.last_exit = None;
    env.launchd.replace(PRODUCTION.own_label, Ok(job));
    env.run_healthy_log();
    assert_eq!(
        env.line("watchdog job:"),
        "watchdog job: loaded but not running last_exit=none  [FAIL]"
    );
}

#[test]
fn watchdog_job_launchctl_error_fails_with_its_hint() {
    let env = Env::healthy();
    env.launchd.replace(
        PRODUCTION.own_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("watchdog job:"),
        "watchdog job: error: /bin/launchctl timed out  [FAIL]"
    );
    assert!(
        env.lines()
            .contains(&"    hint: the system may be overloaded; it will retry".to_owned())
    );
    assert_failed(&env, code, "watchdog job:", "watchdog job");
}

// ---- watchdog log ----

#[test]
fn watchdog_log_unreadable_fails() {
    let env = Env::healthy();
    let code = env.run(
        Err(OsError::Errno {
            op: "read log file",
            errno: libc::ENOENT,
        }),
        false,
    );
    assert_eq!(
        env.line("watchdog log:"),
        "watchdog log: unreadable: read log file failed: errno 2  [FAIL]"
    );
    assert!(
        env.lines()
            .contains(&"    hint: check the watchdog job line above".to_owned())
    );
    assert_failed(&env, code, "watchdog log:", "watchdog log");
}

#[test]
fn watchdog_log_without_a_parseable_line_fails() {
    let env = Env::healthy();
    let code = env.run(Ok("garbage\n\nnot a log line\n".to_owned()), false);
    assert_eq!(
        env.line("watchdog log:"),
        "watchdog log: no parseable line  [FAIL]"
    );
    assert!(
        env.lines()
            .contains(&"    hint: check the watchdog job line above".to_owned())
    );
    assert_failed(&env, code, "watchdog log:", "watchdog log");
}

#[test]
fn watchdog_log_stale_fails() {
    let env = Env::healthy();
    let log = format!("{}\n", status_line(7201));
    let code = env.run(Ok(log), false);
    assert_eq!(
        env.line("watchdog log:"),
        "watchdog log: newest line 2h0m ago  [FAIL]"
    );
    assert_failed(&env, code, "watchdog log:", "watchdog log");
}

#[test]
fn watchdog_log_exactly_at_the_limit_is_ok() {
    let env = Env::healthy();
    let log = format!("{}\n", status_line(7200));
    let code = env.run(Ok(log), false);
    assert_eq!(code, 0);
    assert!(env.line("watchdog log:").ends_with("[OK]"));
}

#[test]
fn watchdog_log_newest_line_wins_over_file_order() {
    let env = Env::healthy();
    let log = format!("{}\n{}\n", status_line(60), status_line(5000));
    env.run(Ok(log), false);
    assert_eq!(
        env.line("watchdog log:"),
        "watchdog log: newest line 0h1m ago  [OK]"
    );
}

#[test]
fn watchdog_log_line_from_the_future_counts_as_age_zero() {
    let env = Env::healthy();
    let log = format!("{}\n", status_line(-30));
    env.run(Ok(log), false);
    assert_eq!(
        env.line("watchdog log:"),
        "watchdog log: newest line 0h0m ago  [OK]"
    );
}

// ---- fseventsd ----

#[test]
fn fseventsd_not_running_fails_and_footprint_cannot_be_read() {
    let env = Env::healthy();
    env.launchd
        .replace(PRODUCTION.fseventsd_label, Ok(job_with_pid(None)));
    let code = env.run_healthy_log();
    assert_eq!(env.line("fseventsd:"), "fseventsd:    not running  [FAIL]");
    assert_eq!(
        env.line("footprint:"),
        "footprint:    unavailable: no fseventsd process to read  [FAIL]"
    );
    assert_failed(&env, code, "fseventsd:", "fseventsd, footprint");
}

#[test]
fn fseventsd_launchd_error_fails() {
    let env = Env::healthy();
    env.launchd.replace(
        PRODUCTION.fseventsd_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("fseventsd:"),
        "fseventsd:    error: /bin/launchctl timed out  [FAIL]"
    );
    assert_failed(&env, code, "fseventsd:", "fseventsd, footprint");
}

#[test]
fn fseventsd_wrong_path_fails() {
    let env = Env::healthy();
    env.set_snapshot(snapshot(100 * MIB, START, 0, "/tmp/evil"));
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("fseventsd:"),
        "fseventsd:    pid=1234 age=3h25m  [FAIL]"
    );
    assert!(env.lines().contains(&format!(
        "    hint: the executable is /tmp/evil, expected {F1}"
    )));
    assert_failed(&env, code, "fseventsd:", "fseventsd");
}

#[test]
fn fseventsd_unreadable_path_fails_with_sudo_hint() {
    let env = Env::healthy();
    let mut snap = snapshot(100 * MIB, START, 0, F1);
    snap.exe_path = Err(eperm());
    env.set_snapshot(snap);
    let code = env.run_healthy_log();
    assert!(
        env.lines().contains(
            &"    hint: cannot read the executable path (proc_pid_rusage failed: errno 1); run with sudo"
                .to_owned()
        ),
        "{}",
        env.out.text()
    );
    assert_failed(&env, code, "fseventsd:", "fseventsd");
}

#[test]
fn fseventsd_unreadable_path_without_a_known_hint_says_only_why() {
    let env = Env::healthy();
    let mut snap = snapshot(100 * MIB, START, 0, F1);
    snap.exe_path = Err(OsError::Errno {
        op: "proc_pidpath",
        errno: libc::ESRCH,
    });
    env.set_snapshot(snap);
    env.run_healthy_log();
    assert!(env.lines().contains(
        &"    hint: cannot read the executable path (proc_pidpath failed: errno 3)".to_owned()
    ));
}

#[test]
fn fseventsd_age_is_a_question_mark_when_start_is_unavailable() {
    let env = Env::healthy();
    let mut snap = snapshot(100 * MIB, START, 0, F1);
    snap.start = Err(eperm());
    env.set_snapshot(snap);
    let code = env.run_healthy_log();
    assert_eq!(env.line("fseventsd:"), "fseventsd:    pid=1234 age=?  [OK]");
    assert_eq!(code, 0);
}

// ---- footprint ----

#[test]
fn footprint_over_one_gib_fails() {
    let env = Env::healthy();
    env.set_snapshot(snapshot(2048 * MIB, START, 0, F1));
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("footprint:"),
        "footprint:    2048 MiB (over 1 GiB; the watchdog restarts it after two readings over 1 GiB)  [FAIL]"
    );
    assert_failed(&env, code, "footprint:", "footprint");
}

#[test]
fn footprint_of_exactly_one_gib_is_ok() {
    let env = Env::healthy();
    env.set_snapshot(snapshot(1 << 30, START, 0, F1));
    let code = env.run_healthy_log();
    assert_eq!(env.line("footprint:"), "footprint:    1024 MiB  [OK]");
    assert_eq!(code, 0);
}

#[test]
fn non_root_footprint_fails_with_sudo_hint() {
    let env = Env::healthy();
    let mut snap = snapshot(100 * MIB, START, 0, F1);
    snap.footprint = Err(eperm());
    env.set_snapshot(snap);
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("footprint:"),
        "footprint:    error: proc_pid_rusage failed: errno 1  [FAIL]"
    );
    assert!(env.lines().contains(&"    hint: run with sudo".to_owned()));
    assert_failed(&env, code, "footprint:", "footprint");
}

#[test]
fn footprint_eacces_also_says_run_with_sudo() {
    let env = Env::healthy();
    let mut snap = snapshot(100 * MIB, START, 0, F1);
    snap.footprint = Err(OsError::Errno {
        op: "proc_pid_rusage",
        errno: libc::EACCES,
    });
    env.set_snapshot(snap);
    env.run_healthy_log();
    assert!(env.lines().contains(&"    hint: run with sudo".to_owned()));
}

#[test]
fn footprint_other_error_uses_the_error_hint_or_none() {
    let env = Env::healthy();
    let mut snap = snapshot(100 * MIB, START, 0, F1);
    snap.footprint = Err(log_timeout());
    env.set_snapshot(snap);
    env.run_healthy_log();
    assert!(
        env.lines()
            .contains(&"    hint: the system may be overloaded; it will retry".to_owned())
    );

    let env = Env::healthy();
    let mut snap = snapshot(100 * MIB, START, 0, F1);
    snap.footprint = Err(OsError::Errno {
        op: "proc_pid_rusage",
        errno: libc::ESRCH,
    });
    env.set_snapshot(snap);
    env.run_healthy_log();
    assert!(!env.lines().iter().any(|l| l.contains("hint:")));
}

// ---- warning ----

fn one_match(pid_raw: u32, seconds_ago: i64) -> SearchResult {
    found(vec![Match {
        pid: pid_raw,
        at: at(seconds_ago),
    }])
}

#[test]
fn warning_for_the_current_process_fails() {
    let env = Env::healthy();
    env.search.push(Ok(one_match(1234, 90)));
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("warning:"),
        "warning:      1 for the current process, latest 2027-01-15T07:58:30Z; the watchdog acts within 2 min unless in cooldown  [FAIL]"
    );
    assert_failed(&env, code, "warning:", "warning");
}

#[test]
fn warning_latest_is_the_newest_of_several() {
    let env = Env::healthy();
    env.search.push(Ok(found(vec![
        Match {
            pid: 1234,
            at: at(300),
        },
        Match {
            pid: 1234,
            at: at(60),
        },
        Match {
            pid: 1234,
            at: at(200),
        },
    ])));
    env.run_healthy_log();
    assert!(
        env.line("warning:")
            .starts_with("warning:      3 for the current process, latest 2027-01-15T07:59:00Z;")
    );
}

#[test]
fn warning_for_an_old_process_is_ok() {
    let env = Env::healthy();
    env.search.push(Ok(one_match(999, 300)));
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("warning:"),
        "warning:      none for the current process (old process, matches: 1)  [OK]"
    );
    assert_eq!(code, 0);
}

#[test]
fn warning_mixed_pids_fails_and_counts_only_the_current_one() {
    let env = Env::healthy();
    env.search.push(Ok(found(vec![
        Match {
            pid: 999,
            at: at(500),
        },
        Match {
            pid: 1234,
            at: at(100),
        },
    ])));
    env.run_healthy_log();
    assert!(
        env.line("warning:")
            .starts_with("warning:      1 for the current process, latest 2027-01-15T07:58:20Z;")
    );
}

#[test]
fn warning_with_no_running_fseventsd_treats_matches_as_old() {
    let env = Env::healthy();
    env.launchd
        .replace(PRODUCTION.fseventsd_label, Ok(job_with_pid(None)));
    env.search.push(Ok(one_match(1234, 100)));
    env.run_healthy_log();
    assert_eq!(
        env.line("warning:"),
        "warning:      none for the current process (old process, matches: 1)  [OK]"
    );
}

#[test]
fn warning_search_error_fails() {
    let env = Env::healthy();
    env.search.push(Err(log_timeout()));
    let code = env.run_healthy_log();
    assert_eq!(
        env.line("warning:"),
        "warning:      error: /usr/bin/log timed out  [FAIL]"
    );
    assert!(
        env.lines()
            .contains(&"    hint: the system may be overloaded; it will retry".to_owned())
    );
    assert_failed(&env, code, "warning:", "warning");
}

#[test]
fn warning_search_error_without_a_hint_prints_no_hint() {
    let env = Env::healthy();
    env.search.push(Err(OsError::Parse {
        what: "log output",
        detail: "bad".to_owned(),
    }));
    env.run_healthy_log();
    assert!(!env.lines().iter().any(|l| l.contains("hint:")));
}

// ---- last restart ----

#[test]
fn last_restart_none() {
    let env = Env::healthy();
    let log = format!("{}\n", status_line(100));
    let code = env.run(Ok(log), false);
    assert_eq!(env.line("last restart:"), "last restart: none in log  [OK]");
    assert_eq!(code, 0);
}

#[test]
fn last_restart_none_when_the_log_is_unreadable() {
    let env = Env::healthy();
    env.run(Err(eperm()), false);
    assert_eq!(env.line("last restart:"), "last restart: none in log  [OK]");
}

#[test]
fn last_restart_estimate_from_escaped_line() {
    let env = Env::healthy();
    // The reason has a space and a quote, so the daemon wrote it escaped.
    let line = restart_line(120, "size over \"1 GiB\"");
    assert!(
        line.contains("reason=\"size over \\\"1 GiB\\\"\""),
        "{line}"
    );
    let log = format!("{}\n{line}\n", status_line(60));
    env.run(Ok(log), false);
    assert_eq!(
        env.line("last restart:"),
        "last restart: 2027-01-15T07:58:00Z reason=size over \"1 GiB\" cooldown_left≈13m (from log; an estimate)  [OK]"
    );
}

#[test]
fn last_restart_takes_the_newest_restart_line() {
    let env = Env::healthy();
    let log = format!(
        "{}\n{}\n{}\n",
        restart_line(60, "newest"),
        restart_line(4000, "older"),
        status_line(10)
    );
    env.run(Ok(log), false);
    assert!(
        env.line("last restart:")
            .starts_with("last restart: 2027-01-15T07:59:00Z reason=newest ")
    );
}

#[test]
fn last_restart_cooldown_is_zero_once_over() {
    let env = Env::healthy();
    let log = format!("{}\n", restart_line(901, "warning"));
    env.run(Ok(log), false);
    assert_eq!(
        env.line("last restart:"),
        "last restart: 2027-01-15T07:44:59Z reason=warning cooldown_left≈0m (from log; an estimate)  [OK]"
    );
}

#[test]
fn last_restart_cooldown_rounds_up_and_clamps_future_lines() {
    let env = Env::healthy();
    let log = format!("{}\n", restart_line(840, "warning"));
    env.run(Ok(log), false);
    // 60 s left rounds up to 1 minute.
    assert!(
        env.line("last restart:")
            .contains("cooldown_left≈1m (from log")
    );

    let env = Env::healthy();
    let log = format!("{}\n", restart_line(-100, "warning"));
    env.run(Ok(log), false);
    // A line stamped in the future (clock change) counts as just now.
    assert!(
        env.line("last restart:")
            .contains("cooldown_left≈15m (from log")
    );
}

#[test]
fn last_restart_without_a_reason_field_shows_a_question_mark() {
    let env = Env::healthy();
    let line = LogLine::new(at(60), Level::Info, Event::Restart)
        .kv("pid", 1)
        .render();
    env.run(Ok(format!("{line}\n")), false);
    assert!(env.line("last restart:").contains(" reason=? "));
}

#[test]
fn last_restart_reason_cannot_forge_report_lines() {
    let env = Env::healthy();
    let line = restart_line(60, "x\nOK\nPROBLEMS: none");
    env.run(Ok(format!("{line}\n")), false);
    let lines = env.lines();
    assert_eq!(lines.iter().filter(|l| l.as_str() == "OK").count(), 1);
    assert!(
        env.line("last restart:")
            .contains("reason=x?OK?PROBLEMS: none ")
    );
}

#[test]
fn last_restart_reason_is_bounded() {
    let env = Env::healthy();
    let line = restart_line(60, &"r".repeat(5000));
    env.run(Ok(format!("{line}\n")), false);
    let shown = env.line("last restart:");
    assert!(shown.len() < 800, "{}", shown.len());
    assert!(shown.contains("rrr..."));
}

// ---- verbose ----

#[test]
fn quiet_mode_prints_no_detail_lines() {
    let env = Env::healthy();
    env.run_healthy_log();
    assert!(
        !env.lines()
            .iter()
            .any(|l| l.starts_with("    ") && !l.starts_with("    searching")),
        "{}",
        env.out.text()
    );
}

#[test]
fn verbose_shows_raw_launchctl_and_log_argv() {
    let env = Env::healthy();
    env.search.push(Ok(SearchResult {
        matches: vec![Match {
            pid: 999,
            at: at(300),
        }],
        argv: ["show", "--last", "600s"].map(str::to_owned).to_vec(),
        output: "first line\nsecond line\n".to_owned(),
        elapsed: Duration::from_millis(1500),
    }));
    let code = env.run(Ok(healthy_log()), true);
    assert_eq!(code, 0);
    let lines = env.lines();
    for expected in [
        "    launchctl: state = running",
        "    launchctl: pid = 400",
        "    launchctl: last exit code = 0",
        "    command: /usr/bin/log show --last 600s",
        "    elapsed: 1.5 s",
        "    output (23 bytes):",
        "      first line",
        "      second line",
        "    match: pid=999 at 2027-01-15T07:55:00Z (UTC)",
    ] {
        assert!(
            lines.contains(&expected.to_owned()),
            "missing {expected:?} in:\n{}",
            env.out.text()
        );
    }
}

#[test]
fn verbose_details_come_directly_under_their_sub_check_line() {
    let env = Env::healthy();
    env.run(Ok(healthy_log()), true);
    let lines = env.lines();
    let job = lines
        .iter()
        .position(|l| l.starts_with("watchdog job:"))
        .unwrap();
    assert_eq!(lines[job + 1], "    launchctl: state = running");
    let warning = lines
        .iter()
        .position(|l| l.starts_with("warning:"))
        .unwrap();
    assert!(lines[warning + 1].starts_with("    command: /usr/bin/log"));
}

#[test]
fn verbose_shows_identity_footprint_fraction_min_age_and_source_line() {
    let env = Env::healthy();
    let restart = restart_line(300, "warning");
    let log = format!("{}\n{restart}\n", status_line(600));
    let code = env.run(Ok(log), true);
    assert_eq!(code, 0);
    let lines = env.lines();
    for expected in [
        // watchdog log
        "    newest line: 2027-01-15T07:55:00Z (UTC)",
        "    lines read: 2 parsed of 2",
        // fseventsd
        "    identity: OK (launchd pid, executable path, start time and uid all match)",
        "    started: 2027-01-15T04:35:00Z (UTC)",
        &format!("    executable: {F1}"),
        "    uid: 0",
        "    minimum age: 12300 s old, needs 60 s; a restart would be allowed",
        // footprint
        "    bytes: 104857600 (0.098 of the 1 GiB threshold)",
        // last restart
        "    restart time: 2027-01-15T07:55:00Z (UTC)",
        &format!("    source line: {restart}"),
    ] {
        assert!(
            lines.contains(&expected.to_owned()),
            "missing {expected:?} in:\n{}",
            env.out.text()
        );
    }
}

#[test]
fn verbose_identity_failure_and_young_process() {
    let env = Env::healthy();
    // Started 30 s ago, and the executable is not fseventsd.
    env.set_snapshot(snapshot(100 * MIB, at(30), 0, "/tmp/evil"));
    env.run(Ok(healthy_log()), true);
    let text = env.out.text();
    assert!(
        text.contains(&format!(
            "    identity: FAIL exe_path: /tmp/evil is not {F1}\n"
        )),
        "{text}"
    );
    assert!(
        text.contains(
            "    minimum age: 30 s old, needs 60 s; the watchdog would not restart it yet\n"
        ),
        "{text}"
    );
}

#[test]
fn verbose_unknown_start_means_identity_and_age_unverified() {
    let env = Env::healthy();
    let mut snap = snapshot(100 * MIB, START, 0, F1);
    snap.start = Err(eperm());
    snap.uid = Err(eperm());
    snap.exe_path = Err(eperm());
    snap.footprint = Err(eperm());
    env.set_snapshot(snap);
    env.run(Ok(healthy_log()), true);
    let text = env.out.text();
    for expected in [
        "    identity: not verified (start time unavailable)\n",
        "    started: unavailable (proc_pid_rusage failed: errno 1)\n",
        "    executable: unavailable (proc_pid_rusage failed: errno 1)\n",
        "    uid: unavailable (proc_pid_rusage failed: errno 1)\n",
        "    minimum age: unknown (start time unavailable)\n",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    // The footprint error carries no byte details.
    assert!(!text.contains("    bytes:"));
}

#[test]
fn verbose_with_no_fseventsd_pid_prints_no_process_details() {
    let env = Env::healthy();
    env.launchd.replace(
        PRODUCTION.fseventsd_label,
        Ok(JobState {
            loaded: true,
            pid: None,
            last_exit: None,
            raw: vec!["state = waiting".to_owned()],
        }),
    );
    env.run(Ok(healthy_log()), true);
    let text = env.out.text();
    assert!(text.contains("    launchctl: state = waiting\n"), "{text}");
    assert!(!text.contains("    identity:"));
    assert!(!text.contains("    started:"));
}

#[test]
fn verbose_launchd_error_for_fseventsd_prints_no_launchctl_lines_for_it() {
    let env = Env::healthy();
    env.launchd.replace(
        PRODUCTION.fseventsd_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
    env.run(Ok(healthy_log()), true);
    assert!(!env.out.text().contains("    identity:"));
}

#[test]
fn verbose_search_error_and_empty_output() {
    let env = Env::healthy();
    env.search.push(Err(log_timeout()));
    env.run(Ok(healthy_log()), true);
    let text = env.out.text();
    assert!(!text.contains("    command:"), "{text}");

    let env = Env::healthy();
    env.search.push(Ok(SearchResult {
        matches: Vec::new(),
        argv: vec!["show".to_owned()],
        output: String::new(),
        elapsed: Duration::from_millis(250),
    }));
    env.run(Ok(healthy_log()), true);
    let text = env.out.text();
    assert!(text.contains("    output: (empty)\n"), "{text}");
    assert!(text.contains("    elapsed: 0.2 s\n") || text.contains("    elapsed: 0.3 s\n"));
}

#[test]
fn verbose_last_restart_none_has_no_source_line() {
    let env = Env::healthy();
    env.run(Ok(format!("{}\n", status_line(10))), true);
    assert!(!env.out.text().contains("source line:"));
}

#[test]
fn verbose_log_read_error_and_unparseable_lines() {
    let env = Env::healthy();
    env.run(Err(eperm()), true);
    assert!(!env.out.text().contains("newest line:"));

    let env = Env::healthy();
    env.run(Ok(format!("junk\n{}\nmore junk\n", status_line(10))), true);
    assert!(env.out.text().contains("    lines read: 1 parsed of 3\n"));
}

#[test]
fn echoed_external_text_is_bounded_and_cleaned() {
    let env = Env::healthy();
    let mut job = watchdog_job();
    job.raw = vec![
        format!("evil \u{1b}[31m{}", "x".repeat(2000)),
        "tab\tseparated".to_owned(),
    ];
    env.launchd.replace(PRODUCTION.own_label, Ok(job));
    env.search.push(Ok(SearchResult {
        matches: Vec::new(),
        argv: vec!["show".to_owned(), "y".repeat(2000)],
        output: "z".repeat(3000),
        elapsed: Duration::ZERO,
    }));
    env.run(Ok(healthy_log()), true);
    let lines = env.lines();
    for line in &lines {
        assert!(line.len() < 700, "{} bytes: {line:.60}", line.len());
        assert!(!line.contains('\u{1b}') && !line.contains('\t'));
    }
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("    launchctl: evil ?[31mxxx"))
    );
    assert!(lines.contains(&"    launchctl: tab?separated".to_owned()));
    assert!(lines.iter().any(|l| l.ends_with("yyy...")));
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("      zzz") && l.ends_with("..."))
    );
}

#[test]
fn bounded_never_splits_a_character() {
    let text = "é".repeat(400);
    let shown = bounded(&text);
    assert!(shown.ends_with("..."));
    assert!(shown.len() <= MAX_DETAIL_BYTES + 3);
    assert!(shown.starts_with("éé"));
    assert_eq!(bounded("short"), "short");
}

#[test]
fn error_text_in_values_is_bounded() {
    let env = Env::healthy();
    env.launchd.replace(
        PRODUCTION.own_label,
        Err(OsError::Exit {
            cmd: "launchctl",
            code: 113,
            stderr: "s".repeat(5000),
        }),
    );
    env.run_healthy_log();
    let line = env.line("watchdog job:");
    assert!(line.len() < 700, "{}", line.len());
    assert!(line.contains("..."));
}

#[test]
fn age_formatting() {
    assert_eq!(hours_minutes(0), "0h0m");
    assert_eq!(hours_minutes(59), "0h0m");
    assert_eq!(hours_minutes(3600 + 120), "1h2m");
    assert_eq!(hours_minutes(-5), "0h0m");
}

#[test]
fn problems_line_lists_every_failed_check_in_order() {
    let env = Env::healthy();
    env.launchd.replace(
        PRODUCTION.own_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
    env.set_snapshot(snapshot(2048 * MIB, START, 0, F1));
    env.search.push(Err(log_timeout()));
    let code = env.run(Err(eperm()), false);
    assert_eq!(code, 1);
    assert_eq!(
        env.lines().last().unwrap(),
        "PROBLEMS: watchdog job, watchdog log, footprint, warning"
    );
    assert_six_lines(&env);
}

#[test]
fn verbose_caps_long_lists_of_matches() {
    let env = Env::healthy();
    let matches = (0..25)
        .map(|n| Match {
            pid: 999,
            at: at(300 + n),
        })
        .collect();
    env.search.push(Ok(found(matches)));
    env.run(Ok(healthy_log()), true);
    let lines = env.lines();
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.starts_with("    match: "))
            .count(),
        MAX_DETAIL_LINES
    );
    assert!(lines.contains(&"    ... and 5 more".to_owned()));
}

// ---- A failed identity check is a problem, not a detail -----------------

#[test]
fn verbose_identity_failure_alone_fails_the_check() {
    let env = Env::healthy();
    // Everything the quiet report looks at is right (pid, path, start);
    // only the identity check sees that it does not run as root.
    env.set_snapshot(snapshot(100 * MIB, START, 501, F1));
    let code = env.run(Ok(healthy_log()), true);
    let text = env.out.text();
    assert_eq!(code, 1, "{text}");
    assert!(env.line("fseventsd:").ends_with("[FAIL]"), "{text}");
    assert!(
        text.contains(
            "    hint: the identity check failed (uid: process runs as uid 501, not 0); \
             the watchdog would not restart this process\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("    identity: FAIL uid: process runs as uid 501, not 0\n"),
        "{text}"
    );
    assert_eq!(env.lines().last().unwrap(), "PROBLEMS: fseventsd");
}

#[test]
fn verbose_identity_lookup_error_fails_the_check() {
    let env = Env::healthy();
    // The report's own launchd lookup works; the identity check's
    // lookup, right after it, times out.
    env.launchd.push(
        PRODUCTION.fseventsd_label,
        Err(OsError::Timeout {
            cmd: "/bin/launchctl",
        }),
    );
    let code = env.run(Ok(healthy_log()), true);
    let text = env.out.text();
    assert_eq!(code, 1, "{text}");
    assert!(env.line("fseventsd:").ends_with("[FAIL]"), "{text}");
    assert!(
        text.contains("    identity: FAIL launchd: /bin/launchctl timed out\n"),
        "{text}"
    );
    assert_eq!(env.lines().last().unwrap(), "PROBLEMS: fseventsd");
}

#[test]
fn verbose_identity_hint_is_bounded_and_cannot_forge_lines() {
    let env = Env::healthy();
    // The identity check's lookup fails with text from outside.
    env.launchd.push(
        PRODUCTION.fseventsd_label,
        Err(OsError::Exit {
            cmd: "launchctl",
            code: 1,
            stderr: format!("bad\nOK\n{}", "x".repeat(2000)),
        }),
    );
    let code = env.run(Ok(healthy_log()), true);
    assert_eq!(code, 1);
    let hint = env
        .lines()
        .into_iter()
        .find(|l| l.starts_with("    hint: the identity check failed"))
        .expect("the identity hint");
    assert!(hint.len() < 700, "{}", hint.len());
    assert!(!env.lines().contains(&"OK".to_owned()));
}
