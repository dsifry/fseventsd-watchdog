//! The watchdog: decides when to restart fseventsd, and runs the loop.
//!
//! Every tick (spec "Shape", "Trigger 1", "Trigger 2", "Safety rails"):
//!
//! 1. Find the target: launchd's fseventsd pid plus that process's start
//!    time. No target → log why and skip both triggers. Only real
//!    evidence (launchd reports no pid, or a different pid or start)
//!    counts as a target change; a transient read failure skips the
//!    tick and keeps the per-target state (size count, pending warning).
//! 2. Size: two readings in a row over 1 GiB for the same target make
//!    it a candidate, on a tick whose own reading was over 1 GiB. A
//!    failed read is not a reading: it keeps the count, and it never
//!    starts a restart.
//! 3. Warning: on every second tick, search the log for the overflow
//!    warning; at startup (and, if that fails, at most every 10 minutes
//!    until it succeeds) search back to the target's start. A warning
//!    from the target stays pending until a SIGTERM is delivered to
//!    it or the target changes. It needs no footprint reading.
//! 4. Act on a candidate if it passes, in order: minimum age, cooldown,
//!    and (inside [`restart`]) identity.
//! 5. Write the hourly status line.
//!
//! Only [`restart`] signals anything; this module never does.

use crate::config::{
    COOLDOWN, Config, MIN_AGE, RESTART_WARN_COUNT, RESTART_WARN_WINDOW, STARTUP_SEARCH_RETRY,
    STATUS_INTERVAL, THRESHOLD_BYTES, THRESHOLD_READINGS, TICK, WARNING_POLL_EVERY_TICKS,
};
use crate::logline::{Event, Level, LogLine, write_line};
use crate::os::logsearch::poll_since;
use crate::restart::{RestartCtx, restart};
use crate::timefmt::format_rfc3339;
use crate::traits::{Clock, Launchd, LogSearch, Match, Procs, Signals, Window};
use crate::types::{OsError, Pid, Target, UtcMicros};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[cfg(test)]
#[path = "watchdog_tests.rs"]
mod tests;

/// Most bytes of an error's text copied into one log value.
const MAX_DETAIL_BYTES: usize = 512;

/// One second in microseconds.
const MICROS_PER_SEC: i64 = 1_000_000;

/// [`MIN_AGE`] in microseconds, to compare with wall-clock times.
const MIN_AGE_MICROS: i64 = MIN_AGE.as_secs() as i64 * MICROS_PER_SEC;

/// Hint logged when launchd reports no running fseventsd.
const RELAUNCH_HINT: &str =
    "launchd normally relaunches it within seconds; if this persists, reboot";

/// Hint on the rate warning.
const RATE_HINT: &str = "fseventsd is being restarted unusually often; look at the workload";

/// Error sources, used as `what=` and to collapse repeated errors.
const SRC_LAUNCHD: &str = "launchd";
const SRC_START: &str = "start";
const SRC_FOOTPRINT: &str = "footprint";
const SRC_SEARCH: &str = "search";
const SRC_STARTUP_SEARCH: &str = "startup_search";

/// Restart reasons (the `reason=` of the `restart` line).
const TRIGGER_WARNING: &str = "warning";
const TRIGGER_SIZE: &str = "size";

/// The adapters the watchdog talks to the OS through. The watchdog owns
/// them.
pub struct Deps<L: Launchd, R: Launchd, P: Procs, S: Signals, G: LogSearch, C: Clock> {
    /// Reads fseventsd's launchd job on every tick. Honours the stop flag.
    pub launchd: L,
    /// The `Launchd` handed to [`restart`]: it must ignore the stop flag,
    /// so a restart already under way is never cut short.
    pub restart_launchd: R,
    /// Reads process facts.
    pub procs: P,
    /// Sends signals; only ever used through [`restart`].
    pub signals: S,
    /// Searches the unified log.
    pub search: G,
    /// Time and sleeping.
    pub clock: C,
}

/// The startup search while it has not yet succeeded.
#[derive(Debug, Clone, Copy)]
struct StartupSearch {
    /// The target it searches for, fixed at the first attempt.
    target: Option<Target>,
    /// Monotonic time of the last attempt.
    last_attempt: Option<Duration>,
}

/// What one tick learned about fseventsd.
enum Observed {
    /// The current target and its footprint reading.
    Target(Target, Result<u64, OsError>),
    /// Evidence that there is no target: launchd reports no pid, or
    /// (not running as root) its start time cannot be read at all.
    NoTarget,
    /// A transient failure to read the target: nothing is known, so the
    /// per-target state stays as it was.
    Unknown,
}

/// What the status line reports; `None` prints as `?`.
struct Reading {
    pid: Option<Pid>,
    footprint: Option<u64>,
    age_s: Option<i64>,
}

impl Reading {
    /// Nothing known: no target this tick.
    fn unknown() -> Reading {
        Reading {
            pid: None,
            footprint: None,
            age_s: None,
        }
    }
}

/// The watchdog's state and its view of the world.
pub struct Watchdog<'a, L, R, P, S, G, C, W>
where
    L: Launchd,
    R: Launchd,
    P: Procs,
    S: Signals,
    G: LogSearch,
    C: Clock,
    W: Write,
{
    cfg: &'a Config,
    deps: Deps<L, R, P, S, G, C>,
    /// Set (by the SIGTERM handler) when the daemon should exit.
    stop: &'a AtomicBool,
    /// Where log lines go.
    out: W,
    /// Ticks run so far.
    ticks: u64,
    /// The fseventsd instance seen on the last tick.
    target: Option<Target>,
    /// Consecutive over-threshold readings for `target`.
    over_readings: u32,
    /// A warning for this target, waiting to be acted on.
    pending_warning: Option<Target>,
    /// The last target that got a SIGTERM (delivered, not merely
    /// tried) because of a warning: its warnings are ignored from then
    /// on (act once per target).
    acted_on: Option<Target>,
    /// The startup search, until it succeeds or is dropped.
    startup: Option<StartupSearch>,
    /// Wall time at which the last successful search began.
    last_success: Option<UtcMicros>,
    /// Monotonic time of the last restart that tried to send SIGTERM.
    last_term: Option<Duration>,
    /// Monotonic times of recent restarts that tried to send SIGTERM.
    term_times: VecDeque<Duration>,
    /// The last error text logged per source, while it persists.
    last_errors: HashMap<&'static str, String>,
    /// Errors not logged again because they repeated, since the last
    /// status line.
    repeats: u64,
    /// When the next status line is due (monotonic).
    next_status: Option<Duration>,
}

impl<'a, L, R, P, S, G, C, W> Watchdog<'a, L, R, P, S, G, C, W>
where
    L: Launchd,
    R: Launchd,
    P: Procs,
    S: Signals,
    G: LogSearch,
    C: Clock,
    W: Write,
{
    /// A watchdog that has not ticked yet.
    pub fn new(
        cfg: &'a Config,
        deps: Deps<L, R, P, S, G, C>,
        stop: &'a AtomicBool,
        out: W,
    ) -> Self {
        Watchdog {
            cfg,
            deps,
            stop,
            out,
            ticks: 0,
            target: None,
            over_readings: 0,
            pending_warning: None,
            acted_on: None,
            startup: Some(StartupSearch {
                target: None,
                last_attempt: None,
            }),
            last_success: None,
            last_term: None,
            term_times: VecDeque::new(),
            last_errors: HashMap::new(),
            repeats: 0,
            next_status: None,
        }
    }

    /// Runs until the stop flag is set, then returns the exit status (0).
    ///
    /// Ticks are scheduled on the monotonic clock. A tick that overruns
    /// its slot is followed by a full tick's wait, never by a burst of
    /// catch-up ticks.
    pub fn run(&mut self) -> i32 {
        let line = LogLine::new(self.deps.clock.wall(), Level::Info, Event::Start)
            .kv("version", env!("CARGO_PKG_VERSION"))
            .kv("label", self.cfg.fseventsd_label)
            .kv("tick_s", TICK.as_secs())
            .kv("poll_every_ticks", WARNING_POLL_EVERY_TICKS)
            .kv("threshold_mib", THRESHOLD_BYTES >> 20)
            .kv("readings", THRESHOLD_READINGS)
            .kv("cooldown_s", COOLDOWN.as_secs())
            .kv("min_age_s", MIN_AGE.as_secs());
        write_line(&mut self.out, &line);

        let mut next = self.deps.clock.monotonic();
        while !self.stopping() {
            self.tick();
            next += TICK;
            let now = self.deps.clock.monotonic();
            if now >= next {
                next = now + TICK;
            }
            // Returns early when the stop flag is set; the loop condition
            // then sees it.
            self.deps.clock.sleep(next - now, self.stop);
        }

        let line = LogLine::new(self.deps.clock.wall(), Level::Info, Event::Stop);
        write_line(&mut self.out, &line);
        0
    }

    /// One round of observation and, if warranted, action.
    pub fn tick(&mut self) {
        let poll = (self.ticks + 1).is_multiple_of(u64::from(WARNING_POLL_EVERY_TICKS));
        self.ticks += 1;

        let reading = match self.read_target() {
            Observed::Target(target, footprint) => {
                self.set_target(Some(target));
                let footprint = self.check_size(footprint);
                self.startup_search(target);
                if poll {
                    self.poll(target);
                }
                self.act(target, footprint);
                Reading {
                    pid: Some(target.pid),
                    footprint,
                    age_s: Some(self.age_micros(target) / MICROS_PER_SEC),
                }
            }
            Observed::NoTarget => {
                self.set_target(None);
                Reading::unknown()
            }
            Observed::Unknown => Reading::unknown(),
        };
        self.status(reading);
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn log(&mut self, line: LogLine) {
        write_line(&mut self.out, &line);
    }

    fn line(&self, level: Level, event: Event) -> LogLine {
        LogLine::new(self.deps.clock.wall(), level, event)
    }

    /// The current fseventsd and its footprint reading. When there is
    /// no usable target the reason is logged.
    fn read_target(&mut self) -> Observed {
        let job = match self.deps.launchd.job(self.cfg.fseventsd_label) {
            Ok(job) => job,
            Err(error) => {
                self.report_error(SRC_LAUNCHD, &error);
                return Observed::Unknown;
            }
        };
        self.recovered(SRC_LAUNCHD);
        let Some(pid) = job.pid else {
            let line = self
                .line(Level::Info, Event::Skip)
                .kv("reason", "not_running")
                .hint(Some(RELAUNCH_HINT));
            self.log(line);
            return Observed::NoTarget;
        };
        let snapshot = self.deps.procs.snapshot(pid);
        match snapshot.start {
            Ok(start) => {
                self.recovered(SRC_START);
                Observed::Target(Target { pid, start }, snapshot.footprint)
            }
            Err(error) => {
                self.report_error(SRC_START, &error);
                if is_permission(&error) {
                    Observed::NoTarget
                } else {
                    Observed::Unknown
                }
            }
        }
    }

    /// Records the current target (`None`: launchd reports none). When it
    /// differs from the last one, the size count restarts and a pending
    /// warning is dropped (logged). Never called after a transient read
    /// failure, which says nothing about the target.
    fn set_target(&mut self, new: Option<Target>) {
        if new == self.target {
            return;
        }
        self.target = new;
        self.over_readings = 0;
        if let Some(dropped) = self.pending_warning.take() {
            let new_pid = new.map_or_else(|| "?".to_owned(), |t| t.pid.to_string());
            let line = self
                .line(Level::Info, Event::Skip)
                .kv("reason", "target_changed")
                .kv("dropped", TRIGGER_WARNING)
                .kv("pid", dropped.pid)
                .kv("new_pid", new_pid);
            self.log(line);
        }
    }

    /// Counts over-threshold readings; returns the footprint if it was
    /// read.
    fn check_size(&mut self, footprint: Result<u64, OsError>) -> Option<u64> {
        match footprint {
            Ok(bytes) => {
                self.recovered(SRC_FOOTPRINT);
                if bytes > THRESHOLD_BYTES {
                    self.over_readings = self.over_readings.saturating_add(1);
                } else {
                    self.over_readings = 0;
                }
                Some(bytes)
            }
            Err(error) => {
                // A failed read is not a reading, so the count is left
                // unchanged: it resets only when the target changes or a
                // reading is at or below the threshold.
                self.report_error(SRC_FOOTPRINT, &error);
                None
            }
        }
    }

    /// The startup search: from the target's start, with the longer
    /// deadline; retried no sooner than [`STARTUP_SEARCH_RETRY`] after
    /// a failed attempt; dropped if the target changes first.
    fn startup_search(&mut self, target: Target) {
        let Some(state) = self.startup else {
            return;
        };
        if state.target.is_some_and(|first| first != target) {
            self.startup = None;
            return;
        }
        let now = self.deps.clock.monotonic();
        if state
            .last_attempt
            .is_some_and(|at| now.saturating_sub(at) < STARTUP_SEARCH_RETRY)
        {
            return;
        }
        self.startup = Some(StartupSearch {
            target: Some(target),
            last_attempt: Some(now),
        });
        let began = self.deps.clock.wall();
        let window = Window::Since(target.start);
        if let Some(matches) = self.search(SRC_STARTUP_SEARCH, window, self.cfg.startup_deadline) {
            self.startup = None;
            self.last_success = Some(began);
            self.consider(target, &matches);
        }
    }

    /// The regular warning poll. The window overlaps the last successful
    /// search and never starts before the target did.
    fn poll(&mut self, target: Target) {
        let began = self.deps.clock.wall();
        let window = Window::Since(poll_since(began, self.last_success, target.start));
        if let Some(matches) = self.search(SRC_SEARCH, window, self.cfg.log_deadline) {
            self.last_success = Some(began);
            self.consider(target, &matches);
        }
    }

    /// Runs one search; `None` (with the error logged) if it failed.
    fn search(
        &mut self,
        source: &'static str,
        window: Window,
        deadline: Duration,
    ) -> Option<Vec<Match>> {
        match self.deps.search.search(window, deadline, Some(self.stop)) {
            Ok(result) => {
                self.recovered(source);
                Some(result.matches)
            }
            Err(error) => {
                self.report_error(source, &error);
                None
            }
        }
    }

    /// Sorts search matches: the target's own warnings (not before its
    /// start, to the second) become pending unless already acted on;
    /// everything else is stale.
    fn consider(&mut self, target: Target, matches: &[Match]) {
        for m in matches {
            let current = m.pid == target.pid.get() && m.at.secs() >= target.start.secs();
            let line = if !current {
                self.line(Level::Info, Event::Skip)
                    .kv("reason", "stale")
                    .kv("pid", m.pid)
                    .kv("at", format_rfc3339(m.at))
                    .kv("target_pid", target.pid)
            } else if self.acted_on == Some(target) {
                self.line(Level::Info, Event::Skip)
                    .kv("reason", "already_acted")
                    .kv("pid", m.pid)
                    .kv("at", format_rfc3339(m.at))
            } else {
                self.pending_warning = Some(target);
                continue;
            };
            self.log(line);
        }
    }

    /// Wall-clock age of `target`, in microseconds.
    fn age_micros(&self, target: Target) -> i64 {
        self.deps.clock.wall().0 - target.start.0
    }

    /// Restarts `target` if a trigger fired and the gates allow it.
    ///
    /// `footprint` is this tick's reading, `None` if the read failed.
    /// The size trigger fires only on a tick whose own reading is over
    /// the threshold: a count built up earlier (say during a cooldown)
    /// says nothing about the footprint now. A pending warning needs no
    /// reading.
    fn act(&mut self, target: Target, footprint: Option<u64>) {
        let high_now = footprint.is_some_and(|bytes| bytes > THRESHOLD_BYTES);
        let trigger = if self.pending_warning == Some(target) {
            TRIGGER_WARNING
        } else if high_now && self.over_readings >= THRESHOLD_READINGS {
            TRIGGER_SIZE
        } else {
            return;
        };

        let age = self.age_micros(target);
        if age < MIN_AGE_MICROS {
            let line = self
                .line(Level::Info, Event::Skip)
                .kv("reason", "min_age")
                .kv("trigger", trigger)
                .kv("pid", target.pid)
                .kv("age_s", age / MICROS_PER_SEC);
            self.log(line);
            return;
        }

        let now = self.deps.clock.monotonic();
        if let Some(since_term) = self.last_term.map(|at| now.saturating_sub(at))
            && since_term < COOLDOWN
        {
            let line = self
                .line(Level::Info, Event::Deferred)
                .kv("trigger", trigger)
                .kv("pid", target.pid)
                .kv("footprint_mib", mebibytes(footprint))
                .kv("cooldown_left_s", (COOLDOWN - since_term).as_secs());
            self.log(line);
            return;
        }

        // Not yet started: a stop request abandons the attempt. `restart`
        // checks the same flag once more after its first identity check;
        // once it has sent SIGTERM it runs to completion.
        if self.stopping() {
            return;
        }
        let ctx = RestartCtx {
            cfg: self.cfg,
            launchd: &self.deps.restart_launchd,
            procs: &self.deps.procs,
            signals: &self.deps.signals,
            clock: &self.deps.clock,
            stop: self.stop,
        };
        let outcome = restart(&ctx, &target, trigger, footprint, &mut self.out);
        if outcome.sent_term() {
            self.record_term(target, outcome.term_delivered());
        }
    }

    /// Bookkeeping after a restart that tried to send SIGTERM: start
    /// the cooldown and check the restart rate, whether or not the
    /// signal went out. Only if it was `delivered` is the pending
    /// warning settled; after a failed send the warning stays pending
    /// (and the target is not marked as acted on), so it is tried again
    /// when the cooldown ends.
    ///
    /// The time recorded is when `restart` returned, a little after the
    /// SIGTERM, so the cooldown is never shorter than 15 minutes.
    fn record_term(&mut self, target: Target, delivered: bool) {
        let now = self.deps.clock.monotonic();
        self.last_term = Some(now);
        if delivered && self.pending_warning.take().is_some() {
            self.acted_on = Some(target);
        }
        self.term_times.push_back(now);
        while self
            .term_times
            .front()
            .is_some_and(|at| now.saturating_sub(*at) > RESTART_WARN_WINDOW)
        {
            self.term_times.pop_front();
        }
        if self.term_times.len() > RESTART_WARN_COUNT {
            let line = self
                .line(Level::Warn, Event::Rate)
                .kv("restarts", self.term_times.len())
                .kv("window_s", RESTART_WARN_WINDOW.as_secs())
                .hint(Some(RATE_HINT));
            self.log(line);
        }
    }

    /// Logs an error unless it repeats the last one from `source` (then
    /// it is only counted). Errors seen after a stop request are not
    /// logged: they are usually the stop interrupting a child.
    fn report_error(&mut self, source: &'static str, error: &OsError) {
        if self.stopping() {
            return;
        }
        let text = error.to_string();
        if self.last_errors.get(source) == Some(&text) {
            self.repeats += 1;
            return;
        }
        let line = self
            .line(Level::Error, Event::Error)
            .kv("what", source)
            .kv("detail", bounded(&text))
            .hint(error.hint());
        self.log(line);
        self.last_errors.insert(source, text);
    }

    /// Notes that `source` worked; logs the recovery if it had failed.
    fn recovered(&mut self, source: &'static str) {
        if self.last_errors.remove(source).is_some() {
            let line = self
                .line(Level::Info, Event::Status)
                .kv("recovered", source);
            self.log(line);
        }
    }

    /// Writes the status line once every [`STATUS_INTERVAL`].
    fn status(&mut self, reading: Reading) {
        let now = self.deps.clock.monotonic();
        let due = *self.next_status.get_or_insert(now + STATUS_INTERVAL);
        if now < due {
            return;
        }
        self.next_status = Some(now + STATUS_INTERVAL);
        let line = self
            .line(Level::Info, Event::Status)
            .kv("pid", unknown_or(reading.pid.map(|p| p.to_string())))
            .kv("footprint_mib", mebibytes(reading.footprint))
            .kv("age_s", unknown_or(reading.age_s.map(|a| a.to_string())))
            .kv("repeats", self.repeats);
        self.log(line);
        self.repeats = 0;
    }
}

/// Whether `error` means the watchdog lacks the privilege (not root):
/// a lasting condition, unlike a transient read failure.
fn is_permission(error: &OsError) -> bool {
    matches!(error, OsError::Errno { errno, .. } if *errno == libc::EPERM || *errno == libc::EACCES)
}

/// `value`, or `?` when it is unknown.
fn unknown_or(value: Option<String>) -> String {
    value.unwrap_or_else(|| "?".to_owned())
}

/// A footprint in whole MiB, or `?` when unknown.
fn mebibytes(footprint: Option<u64>) -> String {
    unknown_or(footprint.map(|bytes| (bytes >> 20).to_string()))
}

/// Shortens `text` to at most [`MAX_DETAIL_BYTES`] bytes (plus `...`),
/// never splitting a character.
fn bounded(text: &str) -> String {
    if text.len() <= MAX_DETAIL_BYTES {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(MAX_DETAIL_BYTES);
    format!("{}...", &text[..end])
}
