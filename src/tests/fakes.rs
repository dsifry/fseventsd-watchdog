//! Fakes for the OS traits, so decision logic can be tested without
//! touching the real system (no real process is ever signalled).
//!
//! Every fake keeps its state behind an `Rc`, and is `Clone`: a test
//! hands one clone to the code under test and keeps another to script
//! what happens next and to inspect the calls afterwards.

use crate::traits::{
    Clock, JobState, Launchd, LogSearch, Match, Procs, SearchResult, Signals, Snapshot, Window,
};
use crate::types::{OsError, Pid, Sig, UtcMicros};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A `Pid` for tests; panics if `raw` is not a valid pid.
pub fn pid(raw: i64) -> Pid {
    Pid::new(raw).expect("test pid must be greater than 1")
}

/// A loaded launchd job whose running instance is `pid` (`None`: the
/// job is between instances).
pub fn job_with_pid(pid: Option<Pid>) -> JobState {
    JobState {
        loaded: true,
        pid,
        last_exit: None,
        raw: Vec::new(),
    }
}

/// A snapshot in which every field was read successfully.
pub fn snapshot(footprint: u64, start: UtcMicros, uid: u32, exe_path: &str) -> Snapshot {
    Snapshot {
        footprint: Ok(footprint),
        start: Ok(start),
        uid: Ok(uid),
        exe_path: Ok(exe_path.as_bytes().to_vec()),
    }
}

/// A scheduled stop: raise the flag once monotonic time reaches the point.
type StopAt = (Duration, Rc<AtomicBool>);

/// A fake clock: time moves only when something sleeps or a test
/// advances it.
///
/// It can also be scripted to act when monotonic time reaches a point:
/// raise a stop flag (`set_stop_at`) or jump the wall clock
/// (`jump_wall_at`, the machine slept).
#[derive(Debug, Clone)]
pub struct FakeClock {
    monotonic: Rc<Cell<Duration>>,
    wall: Rc<Cell<UtcMicros>>,
    interruptible_sleeps: Rc<Cell<usize>>,
    /// The length of each interruptible `sleep`, in order.
    sleep_lengths: Rc<RefCell<Vec<Duration>>>,
    /// Raise this flag once monotonic time reaches this point.
    stop_at: Rc<RefCell<Option<StopAt>>>,
    /// `(when monotonic reaches this, move the wall clock by this)`.
    wall_jumps: Rc<RefCell<Vec<(Duration, Duration)>>>,
}

impl FakeClock {
    /// A clock whose monotonic time is zero and whose wall time is `wall`.
    pub fn new(wall: UtcMicros) -> FakeClock {
        FakeClock {
            monotonic: Rc::new(Cell::new(Duration::ZERO)),
            wall: Rc::new(Cell::new(wall)),
            interruptible_sleeps: Rc::new(Cell::new(0)),
            sleep_lengths: Rc::new(RefCell::new(Vec::new())),
            stop_at: Rc::new(RefCell::new(None)),
            wall_jumps: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Moves both the monotonic and the wall clock forward by `d`, then
    /// fires any scripted action whose time has come.
    pub fn advance(&self, d: Duration) {
        self.monotonic.set(self.monotonic.get() + d);
        self.advance_wall(d);
        self.fire_due();
    }

    /// Raises `flag` as soon as monotonic time reaches `at` (checked
    /// whenever the clock advances: sleeps, slow fake calls, tests).
    pub fn set_stop_at(&self, at: Duration, flag: Rc<AtomicBool>) {
        *self.stop_at.borrow_mut() = Some((at, flag));
    }

    /// Moves the wall clock (only) forward by `d` once monotonic time
    /// reaches `at`: the machine slept and woke up.
    pub fn jump_wall_at(&self, at: Duration, d: Duration) {
        self.wall_jumps.borrow_mut().push((at, d));
    }

    /// The length of every interruptible `sleep` so far, in order.
    pub fn sleep_lengths(&self) -> Vec<Duration> {
        self.sleep_lengths.borrow().clone()
    }

    /// Runs the scripted actions that are due at the current time.
    fn fire_due(&self) {
        let now = self.monotonic.get();
        if let Some((at, flag)) = &*self.stop_at.borrow()
            && now >= *at
        {
            flag.store(true, Ordering::SeqCst);
        }
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut *self.wall_jumps.borrow_mut())
            .into_iter()
            .partition(|(at, _)| now >= *at);
        *self.wall_jumps.borrow_mut() = later;
        for (_, d) in due {
            self.advance_wall(d);
        }
    }

    /// Moves only the wall clock forward by `d` (the machine slept, or
    /// the time was changed).
    pub fn advance_wall(&self, d: Duration) {
        let micros = i64::try_from(d.as_micros()).expect("test duration fits in i64");
        self.wall.set(UtcMicros(self.wall.get().0 + micros));
    }

    /// How many times the interruptible `sleep` was called.
    pub fn interruptible_sleeps(&self) -> usize {
        self.interruptible_sleeps.get()
    }
}

impl Clock for FakeClock {
    fn monotonic(&self) -> Duration {
        self.monotonic.get()
    }

    fn wall(&self) -> UtcMicros {
        self.wall.get()
    }

    fn sleep(&self, d: Duration, stop: &AtomicBool) -> bool {
        self.interruptible_sleeps
            .set(self.interruptible_sleeps.get() + 1);
        self.sleep_lengths.borrow_mut().push(d);
        self.advance(d);
        !stop.load(Ordering::SeqCst)
    }

    fn sleep_uninterruptible(&self, d: Duration) {
        self.advance(d);
    }
}

/// A log sink a test can read while the code under test still holds it.
#[derive(Debug, Clone, Default)]
pub struct SharedLog {
    bytes: Rc<RefCell<Vec<u8>>>,
    /// How many bytes had been written at each `flush`.
    flush_points: Rc<RefCell<Vec<usize>>>,
}

impl SharedLog {
    /// An empty log.
    pub fn new() -> SharedLog {
        SharedLog::default()
    }

    /// Everything written so far.
    pub fn text(&self) -> String {
        String::from_utf8(self.bytes.borrow().clone()).expect("log lines are UTF-8")
    }

    /// The lines written so far, without their newlines.
    pub fn lines(&self) -> Vec<String> {
        self.text().lines().map(str::to_owned).collect()
    }

    /// The number of bytes written at each `flush`, in order.
    pub fn flush_points(&self) -> Vec<usize> {
        self.flush_points.borrow().clone()
    }
}

impl Write for SharedLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let written = self.bytes.borrow().len();
        self.flush_points.borrow_mut().push(written);
        Ok(())
    }
}

#[derive(Debug, Default)]
struct LaunchdState {
    queues: HashMap<String, VecDeque<Result<JobState, OsError>>>,
    advance_per_call: Duration,
    calls: Vec<String>,
}

/// A fake `launchctl print`: per label, a queue of results handed out
/// in order; the last one repeats forever. A label with nothing queued
/// is an error, never a guess.
#[derive(Debug, Clone)]
pub struct FakeLaunchd {
    state: Rc<RefCell<LaunchdState>>,
    clock: FakeClock,
}

impl FakeLaunchd {
    /// A fake with nothing queued. `clock` is advanced on each call
    /// when `set_advance_per_call` was used.
    pub fn new(clock: FakeClock) -> FakeLaunchd {
        FakeLaunchd {
            state: Rc::new(RefCell::new(LaunchdState::default())),
            clock,
        }
    }

    /// Queues the next result for `label`.
    pub fn push(&self, label: &str, result: Result<JobState, OsError>) {
        self.state
            .borrow_mut()
            .queues
            .entry(label.to_owned())
            .or_default()
            .push_back(result);
    }

    /// Replaces everything queued for `label` with `result`, which then
    /// repeats: "from now on launchd says this".
    pub fn replace(&self, label: &str, result: Result<JobState, OsError>) {
        self.state
            .borrow_mut()
            .queues
            .insert(label.to_owned(), VecDeque::from([result]));
    }

    /// Makes every `job` call take `d` of fake time (a slow `launchctl`).
    pub fn set_advance_per_call(&self, d: Duration) {
        self.state.borrow_mut().advance_per_call = d;
    }

    /// The labels asked for so far, in order.
    pub fn calls(&self) -> Vec<String> {
        self.state.borrow().calls.clone()
    }
}

impl Launchd for FakeLaunchd {
    fn job(&self, label: &str) -> Result<JobState, OsError> {
        let mut state = self.state.borrow_mut();
        self.clock.advance(state.advance_per_call);
        state.calls.push(label.to_owned());
        let nothing_queued = || OsError::Parse {
            what: "fake launchd",
            detail: format!("nothing queued for {label}"),
        };
        let queue = state.queues.get_mut(label).ok_or_else(nothing_queued)?;
        if queue.len() > 1 {
            queue.pop_front().ok_or_else(nothing_queued)?
        } else {
            queue.front().cloned().ok_or_else(nothing_queued)?
        }
    }
}

#[derive(Debug, Default)]
struct ProcsState {
    snapshots: HashMap<u32, Snapshot>,
    alive: HashSet<u32>,
    is_alive_calls: usize,
    snapshot_calls: usize,
    /// `(after this many is_alive calls, pid, alive)`.
    alive_changes: Vec<(usize, Pid, bool)>,
    /// `(after this many snapshot calls, pid, new snapshot)`.
    snapshot_changes: Vec<(usize, Pid, Snapshot)>,
}

/// Fake process table: a snapshot per pid and a set of live pids, both
/// of which can be scripted to change after a number of calls.
///
/// A pid with no snapshot reads as "no such process" in every field.
#[derive(Debug, Clone, Default)]
pub struct FakeProcs {
    state: Rc<RefCell<ProcsState>>,
}

impl FakeProcs {
    /// An empty process table.
    pub fn new() -> FakeProcs {
        FakeProcs::default()
    }

    /// Sets what `snapshot(pid)` returns from now on.
    pub fn set_snapshot(&self, pid: Pid, snapshot: Snapshot) {
        self.state
            .borrow_mut()
            .snapshots
            .insert(pid.get(), snapshot);
    }

    /// Sets whether `pid` is alive from now on.
    pub fn set_alive(&self, pid: Pid, alive: bool) {
        let mut state = self.state.borrow_mut();
        if alive {
            state.alive.insert(pid.get());
        } else {
            state.alive.remove(&pid.get());
        }
    }

    /// After `calls` total `is_alive` calls have been
    /// answered, `pid` becomes `alive`: the first `calls` calls still
    /// see the old state.
    pub fn set_alive_after(&self, calls: usize, pid: Pid, alive: bool) {
        self.state
            .borrow_mut()
            .alive_changes
            .push((calls, pid, alive));
    }

    /// After `calls` total `snapshot` calls have been answered, `pid`'s
    /// snapshot becomes `snapshot`: the first `calls` calls still see
    /// the old one.
    pub fn set_snapshot_after(&self, calls: usize, pid: Pid, snapshot: Snapshot) {
        self.state
            .borrow_mut()
            .snapshot_changes
            .push((calls, pid, snapshot));
    }

    /// How many times `is_alive` was called.
    pub fn is_alive_calls(&self) -> usize {
        self.state.borrow().is_alive_calls
    }

    /// How many times `snapshot` was called.
    pub fn snapshot_calls(&self) -> usize {
        self.state.borrow().snapshot_calls
    }
}

/// The error every field carries when the pid has no snapshot.
fn no_such_process() -> OsError {
    OsError::Errno {
        op: "fake snapshot",
        errno: libc::ESRCH,
    }
}

impl Procs for FakeProcs {
    fn snapshot(&self, pid: Pid) -> Snapshot {
        let mut state = self.state.borrow_mut();
        let answered = state.snapshot_calls;
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut state.snapshot_changes)
            .into_iter()
            .partition(|(after, _, _)| *after <= answered);
        state.snapshot_changes = later;
        for (_, changed_pid, snapshot) in due {
            state.snapshots.insert(changed_pid.get(), snapshot);
        }
        state.snapshot_calls += 1;
        state
            .snapshots
            .get(&pid.get())
            .cloned()
            .unwrap_or(Snapshot {
                footprint: Err(no_such_process()),
                start: Err(no_such_process()),
                uid: Err(no_such_process()),
                exe_path: Err(no_such_process()),
            })
    }

    fn is_alive(&self, pid: Pid) -> bool {
        let mut state = self.state.borrow_mut();
        let answered = state.is_alive_calls;
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut state.alive_changes)
            .into_iter()
            .partition(|(after, _, _)| *after <= answered);
        state.alive_changes = later;
        for (_, changed_pid, alive) in due {
            if alive {
                state.alive.insert(changed_pid.get());
            } else {
                state.alive.remove(&changed_pid.get());
            }
        }
        state.is_alive_calls += 1;
        state.alive.contains(&pid.get())
    }
}

/// One signal the code under test sent, with the moment it was sent.
#[derive(Debug, Clone, PartialEq)]
pub struct SentSignal {
    pub pid: Pid,
    pub sig: Sig,
    /// The fake monotonic time when it was sent.
    pub at: Duration,
    /// The log lines that had been written by then.
    pub log_before: Vec<String>,
}

#[derive(Debug, Default)]
struct SignalsState {
    sent: Vec<SentSignal>,
    failures: Vec<(Sig, OsError)>,
    /// Raised by every `send`, once it has been recorded.
    raise_on_send: Option<Rc<AtomicBool>>,
}

/// Records signals instead of sending them. Nothing is ever delivered.
#[derive(Debug, Clone)]
pub struct FakeSignals {
    state: Rc<RefCell<SignalsState>>,
    clock: FakeClock,
    log: SharedLog,
}

impl FakeSignals {
    /// A fake that notes, for each signal, the time on `clock` and the
    /// contents of `log` at that moment.
    pub fn new(clock: FakeClock, log: SharedLog) -> FakeSignals {
        FakeSignals {
            state: Rc::new(RefCell::new(SignalsState::default())),
            clock,
            log,
        }
    }

    /// Makes every later `send` of `sig` fail with `error` (the attempt
    /// is still recorded).
    pub fn fail_on(&self, sig: Sig, error: OsError) {
        self.state.borrow_mut().failures.push((sig, error));
    }

    /// Raises `flag` during every later `send`: a stop request that
    /// arrives at the very moment a signal goes out.
    pub fn raise_on_send(&self, flag: Rc<AtomicBool>) {
        self.state.borrow_mut().raise_on_send = Some(flag);
    }

    /// Every send attempted so far, in order.
    pub fn sent(&self) -> Vec<SentSignal> {
        self.state.borrow().sent.clone()
    }

    /// Just the `(pid, signal)` pairs attempted so far, in order.
    pub fn sent_pairs(&self) -> Vec<(Pid, Sig)> {
        self.sent().into_iter().map(|s| (s.pid, s.sig)).collect()
    }
}

impl Signals for FakeSignals {
    fn send(&self, pid: Pid, sig: Sig) -> Result<(), OsError> {
        let mut state = self.state.borrow_mut();
        state.sent.push(SentSignal {
            pid,
            sig,
            at: self.clock.monotonic(),
            log_before: self.log.lines(),
        });
        if let Some(flag) = &state.raise_on_send {
            flag.store(true, Ordering::SeqCst);
        }
        match state.failures.iter().find(|(failing, _)| *failing == sig) {
            Some((_, error)) => Err(error.clone()),
            None => Ok(()),
        }
    }
}

/// A search result with these matches and nothing else of interest.
pub fn found(matches: Vec<Match>) -> SearchResult {
    SearchResult {
        matches,
        argv: Vec::new(),
        output: String::new(),
        elapsed: Duration::ZERO,
    }
}

/// One `search` call the code under test made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchRequest {
    /// The window asked for.
    pub window: Window,
    /// The deadline given.
    pub deadline: Duration,
    /// Whether a stop flag was passed in.
    pub stop_given: bool,
}

#[derive(Debug, Default)]
struct LogSearchState {
    results: VecDeque<Result<SearchResult, OsError>>,
    requests: Vec<SearchRequest>,
    advance_per_call: Duration,
}

/// A fake `log show`: records each request and hands out queued results
/// in order. With nothing queued it finds nothing (an empty success),
/// the normal state of a healthy machine.
#[derive(Debug, Clone)]
pub struct FakeLogSearch {
    state: Rc<RefCell<LogSearchState>>,
    clock: FakeClock,
}

impl FakeLogSearch {
    /// A fake with nothing queued. `clock` is advanced on each call
    /// when `set_advance_per_call` was used.
    pub fn new(clock: FakeClock) -> FakeLogSearch {
        FakeLogSearch {
            state: Rc::new(RefCell::new(LogSearchState::default())),
            clock,
        }
    }

    /// Queues the result of a later search.
    pub fn push(&self, result: Result<SearchResult, OsError>) {
        self.state.borrow_mut().results.push_back(result);
    }

    /// Makes every search take `d` of fake time (a slow `log show`).
    pub fn set_advance_per_call(&self, d: Duration) {
        self.state.borrow_mut().advance_per_call = d;
    }

    /// Every request so far, in order.
    pub fn requests(&self) -> Vec<SearchRequest> {
        self.state.borrow().requests.clone()
    }

    /// Just the windows asked for so far, in order.
    pub fn windows(&self) -> Vec<Window> {
        self.requests().into_iter().map(|r| r.window).collect()
    }
}

impl LogSearch for FakeLogSearch {
    fn search(
        &self,
        window: Window,
        deadline: Duration,
        stop: Option<&AtomicBool>,
    ) -> Result<SearchResult, OsError> {
        let mut state = self.state.borrow_mut();
        state.requests.push(SearchRequest {
            window,
            deadline,
            stop_given: stop.is_some(),
        });
        self.clock.advance(state.advance_per_call);
        state
            .results
            .pop_front()
            .unwrap_or_else(|| Ok(found(Vec::new())))
    }
}

#[cfg(test)]
mod self_tests {
    use super::*;

    const WALL: UtcMicros = UtcMicros(1_000_000_000_000_000);

    #[test]
    fn pid_helper_builds_a_pid() {
        assert_eq!(pid(42).get(), 42);
    }

    #[test]
    fn job_with_pid_is_loaded() {
        let job = job_with_pid(Some(pid(7)));
        assert!(job.loaded);
        assert_eq!(job.pid, Some(pid(7)));
        assert_eq!(job_with_pid(None).pid, None);
    }

    #[test]
    fn snapshot_helper_fills_every_field() {
        let snap = snapshot(5, WALL, 0, "/bin/x");
        assert_eq!(snap.footprint, Ok(5));
        assert_eq!(snap.start, Ok(WALL));
        assert_eq!(snap.uid, Ok(0));
        assert_eq!(snap.exe_path, Ok(b"/bin/x".to_vec()));
    }

    #[test]
    fn clock_sleep_advances_both_and_reports_stop() {
        let clock = FakeClock::new(WALL);
        let stop = AtomicBool::new(false);
        assert!(clock.sleep(Duration::from_secs(2), &stop));
        assert_eq!(clock.monotonic(), Duration::from_secs(2));
        assert_eq!(clock.wall(), UtcMicros(WALL.0 + 2_000_000));
        stop.store(true, Ordering::SeqCst);
        assert!(!clock.sleep(Duration::from_secs(1), &stop));
        assert_eq!(clock.monotonic(), Duration::from_secs(3));
        assert_eq!(clock.interruptible_sleeps(), 2);
    }

    #[test]
    fn clock_uninterruptible_sleep_and_advances() {
        let clock = FakeClock::new(WALL);
        let seen_by_clone = clock.clone();
        clock.sleep_uninterruptible(Duration::from_millis(250));
        assert_eq!(seen_by_clone.monotonic(), Duration::from_millis(250));
        assert_eq!(seen_by_clone.wall(), UtcMicros(WALL.0 + 250_000));
        clock.advance(Duration::from_secs(1));
        assert_eq!(clock.monotonic(), Duration::from_millis(1250));
        clock.advance_wall(Duration::from_secs(3600));
        assert_eq!(clock.monotonic(), Duration::from_millis(1250));
        assert_eq!(clock.wall(), UtcMicros(WALL.0 + 1_250_000 + 3_600_000_000));
        assert_eq!(clock.interruptible_sleeps(), 0);
    }

    #[test]
    fn shared_log_is_readable_through_a_clone() {
        let log = SharedLog::new();
        let mut writer = log.clone();
        writeln!(writer, "one").unwrap();
        writeln!(writer, "two").unwrap();
        writer.flush().unwrap();
        assert_eq!(log.text(), "one\ntwo\n");
        assert_eq!(log.lines(), vec!["one", "two"]);
    }

    #[test]
    fn shared_log_records_where_it_was_flushed() {
        let log = SharedLog::new();
        let mut writer = log.clone();
        writeln!(writer, "one").unwrap();
        writer.flush().unwrap();
        writeln!(writer, "two").unwrap();
        writer.flush().unwrap();
        assert_eq!(log.flush_points(), vec![4, 8]);
    }

    #[test]
    fn launchd_hands_out_queue_then_repeats_last() {
        let clock = FakeClock::new(WALL);
        let launchd = FakeLaunchd::new(clock.clone());
        launchd.push("a", Ok(job_with_pid(Some(pid(10)))));
        launchd.push("a", Ok(job_with_pid(None)));
        launchd.push(
            "b",
            Err(OsError::Timeout {
                cmd: "/bin/launchctl",
            }),
        );
        assert_eq!(launchd.job("a").unwrap().pid, Some(pid(10)));
        assert_eq!(launchd.job("a").unwrap().pid, None);
        assert_eq!(launchd.job("a").unwrap().pid, None);
        assert_eq!(
            launchd.job("b"),
            Err(OsError::Timeout {
                cmd: "/bin/launchctl"
            })
        );
        assert_eq!(launchd.calls(), vec!["a", "a", "a", "b"]);
        assert_eq!(clock.monotonic(), Duration::ZERO);
    }

    #[test]
    fn launchd_unknown_label_is_an_error() {
        let launchd = FakeLaunchd::new(FakeClock::new(WALL));
        let err = launchd.job("nope").unwrap_err();
        assert_eq!(
            err.to_string(),
            "cannot parse fake launchd: nothing queued for nope"
        );
    }

    #[test]
    fn launchd_advances_the_clock_per_call() {
        let clock = FakeClock::new(WALL);
        let launchd = FakeLaunchd::new(clock.clone());
        launchd.push("a", Ok(job_with_pid(None)));
        launchd.set_advance_per_call(Duration::from_secs(10));
        let _ = launchd.job("a");
        let _ = launchd.job("a");
        assert_eq!(clock.monotonic(), Duration::from_secs(20));
    }

    #[test]
    fn procs_snapshot_set_missing_and_scheduled_change() {
        let procs = FakeProcs::new();
        let missing = procs.snapshot(pid(5));
        assert_eq!(missing.start, Err(no_such_process()));
        assert_eq!(missing.uid, Err(no_such_process()));
        assert_eq!(missing.footprint, Err(no_such_process()));
        assert_eq!(missing.exe_path, Err(no_such_process()));

        procs.set_snapshot(pid(5), snapshot(1, WALL, 0, "/a"));
        // One call has been answered; the change lands after two.
        procs.set_snapshot_after(2, pid(5), snapshot(2, WALL, 0, "/b"));
        assert_eq!(procs.snapshot(pid(5)).footprint, Ok(1));
        assert_eq!(procs.snapshot(pid(5)).footprint, Ok(2));
        assert_eq!(procs.snapshot(pid(5)).footprint, Ok(2));
        assert_eq!(procs.snapshot_calls(), 4);
    }

    #[test]
    fn procs_alive_set_and_scheduled_changes() {
        let procs = FakeProcs::new();
        assert!(!procs.is_alive(pid(5)));
        procs.set_alive(pid(5), true);
        assert!(procs.is_alive(pid(5)));
        procs.set_alive(pid(5), false);
        assert!(!procs.is_alive(pid(5)));
        procs.set_alive(pid(5), true);
        // Three calls answered so far; dies after five, back after six.
        procs.set_alive_after(5, pid(5), false);
        procs.set_alive_after(6, pid(5), true);
        assert!(procs.is_alive(pid(5)));
        assert!(procs.is_alive(pid(5)));
        assert!(!procs.is_alive(pid(5)));
        assert!(procs.is_alive(pid(5)));
        assert_eq!(procs.is_alive_calls(), 7);
    }

    #[test]
    fn signals_record_time_and_log_and_can_fail() {
        let clock = FakeClock::new(WALL);
        let log = SharedLog::new();
        let signals = FakeSignals::new(clock.clone(), log.clone());
        let mut writer = log.clone();
        writeln!(writer, "first").unwrap();
        clock.advance(Duration::from_secs(3));
        assert_eq!(signals.send(pid(9), Sig::Term), Ok(()));

        let refused = OsError::Errno {
            op: "kill",
            errno: libc::EPERM,
        };
        signals.fail_on(Sig::Kill, refused.clone());
        assert_eq!(signals.send(pid(9), Sig::Kill), Err(refused));
        assert_eq!(signals.send(pid(9), Sig::Term), Ok(()));

        assert_eq!(
            signals.sent_pairs(),
            vec![
                (pid(9), Sig::Term),
                (pid(9), Sig::Kill),
                (pid(9), Sig::Term)
            ]
        );
        let first = &signals.sent()[0];
        assert_eq!(first.at, Duration::from_secs(3));
        assert_eq!(first.log_before, vec!["first"]);
    }

    #[test]
    fn signals_raise_a_flag_on_send_when_asked() {
        let clock = FakeClock::new(WALL);
        let signals = FakeSignals::new(clock, SharedLog::new());
        let flag = Rc::new(AtomicBool::new(false));
        assert_eq!(signals.send(pid(9), Sig::Term), Ok(()));
        assert!(!flag.load(Ordering::SeqCst), "not asked yet");

        signals.raise_on_send(flag.clone());
        assert!(!flag.load(Ordering::SeqCst), "only a send raises it");
        assert_eq!(signals.send(pid(9), Sig::Term), Ok(()));
        assert!(flag.load(Ordering::SeqCst));
    }

    #[test]
    fn clock_stop_at_raises_flag_when_time_reaches_point() {
        let clock = FakeClock::new(WALL);
        let flag = Rc::new(AtomicBool::new(false));
        clock.set_stop_at(Duration::from_secs(10), flag.clone());
        clock.sleep_uninterruptible(Duration::from_secs(9));
        assert!(!flag.load(Ordering::SeqCst));
        // The interruptible sleep that crosses the point sees the flag.
        assert!(!clock.sleep(Duration::from_secs(1), &flag));
        assert!(flag.load(Ordering::SeqCst));
    }

    #[test]
    fn clock_jump_wall_at_moves_only_wall_once() {
        let clock = FakeClock::new(WALL);
        clock.jump_wall_at(Duration::from_secs(60), Duration::from_secs(3600));
        clock.advance(Duration::from_secs(59));
        assert_eq!(clock.wall(), UtcMicros(WALL.0 + 59_000_000));
        clock.advance(Duration::from_secs(1));
        assert_eq!(clock.monotonic(), Duration::from_secs(60));
        assert_eq!(clock.wall(), UtcMicros(WALL.0 + 3_660_000_000));
        clock.advance(Duration::from_secs(1));
        assert_eq!(clock.wall(), UtcMicros(WALL.0 + 3_661_000_000));
    }

    #[test]
    fn clock_records_interruptible_sleep_lengths() {
        let clock = FakeClock::new(WALL);
        let stop = AtomicBool::new(false);
        clock.sleep(Duration::from_secs(60), &stop);
        clock.sleep_uninterruptible(Duration::from_secs(5));
        clock.sleep(Duration::from_secs(30), &stop);
        assert_eq!(
            clock.sleep_lengths(),
            vec![Duration::from_secs(60), Duration::from_secs(30)]
        );
    }

    #[test]
    fn launchd_replace_discards_the_queue() {
        let launchd = FakeLaunchd::new(FakeClock::new(WALL));
        launchd.push("a", Ok(job_with_pid(Some(pid(10)))));
        launchd.push("a", Ok(job_with_pid(Some(pid(11)))));
        launchd.replace("a", Ok(job_with_pid(Some(pid(12)))));
        assert_eq!(launchd.job("a").unwrap().pid, Some(pid(12)));
        assert_eq!(launchd.job("a").unwrap().pid, Some(pid(12)));
    }

    #[test]
    fn found_has_only_the_matches() {
        let m = Match { pid: 3, at: WALL };
        let result = found(vec![m]);
        assert_eq!(result.matches, vec![m]);
        assert!(result.argv.is_empty());
        assert!(result.output.is_empty());
        assert_eq!(result.elapsed, Duration::ZERO);
    }

    #[test]
    fn log_search_records_requests_and_hands_out_queue() {
        let clock = FakeClock::new(WALL);
        let search = FakeLogSearch::new(clock.clone());
        let m = Match { pid: 3, at: WALL };
        search.push(Ok(found(vec![m])));
        search.push(Err(OsError::Timeout {
            cmd: "/usr/bin/log",
        }));
        search.set_advance_per_call(Duration::from_secs(7));
        let stop = AtomicBool::new(false);

        let first = search.search(Window::Since(WALL), Duration::from_secs(60), Some(&stop));
        assert_eq!(first.unwrap().matches, vec![m]);
        let second = search.search(
            Window::Last(Duration::from_secs(600)),
            Duration::from_secs(1),
            None,
        );
        assert_eq!(
            second,
            Err(OsError::Timeout {
                cmd: "/usr/bin/log"
            })
        );
        // Nothing queued: finds nothing.
        let third = search.search(Window::Since(WALL), Duration::from_secs(60), None);
        assert_eq!(third, Ok(found(Vec::new())));

        assert_eq!(clock.monotonic(), Duration::from_secs(21));
        assert_eq!(
            search.requests()[..2],
            [
                SearchRequest {
                    window: Window::Since(WALL),
                    deadline: Duration::from_secs(60),
                    stop_given: true,
                },
                SearchRequest {
                    window: Window::Last(Duration::from_secs(600)),
                    deadline: Duration::from_secs(1),
                    stop_given: false,
                },
            ]
        );
        assert_eq!(
            search.windows(),
            vec![
                Window::Since(WALL),
                Window::Last(Duration::from_secs(600)),
                Window::Since(WALL)
            ]
        );
    }
}
