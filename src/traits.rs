//! The five seams between the watchdog's decisions and the OS.
//!
//! Decision logic depends only on these traits, so tests drive it with
//! fakes; `src/os/` holds the real implementations.

use crate::types::{OsError, Pid, Sig, UtcMicros};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// What `launchctl print` says about one launchd job.
#[derive(Debug, Clone, PartialEq)]
pub struct JobState {
    /// The job is known to launchd.
    pub loaded: bool,
    /// The running instance's pid, if one is running.
    pub pid: Option<Pid>,
    /// The `last exit code = ...` text, if present.
    pub last_exit: Option<String>,
    /// The lines the values above were read from (for `--check --verbose`).
    pub raw: Vec<String>,
}

/// Reads launchd job state.
pub trait Launchd {
    /// The state of the system-domain job `label`.
    fn job(&self, label: &str) -> Result<JobState, OsError>;
}

/// Facts about one process, each read separately so one failure does not
/// hide the others.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Physical memory footprint in bytes.
    pub footprint: Result<u64, OsError>,
    /// When the process started.
    pub start: Result<UtcMicros, OsError>,
    /// The process's user id.
    pub uid: Result<u32, OsError>,
    /// The executable's path, as raw bytes.
    pub exe_path: Result<Vec<u8>, OsError>,
}

/// Reads process information.
pub trait Procs {
    /// Reads every fact about `pid`.
    fn snapshot(&self, pid: Pid) -> Snapshot;
    /// Whether `pid` still exists.
    fn is_alive(&self, pid: Pid) -> bool;
}

/// Sends signals.
pub trait Signals {
    /// Sends `sig` to `pid`.
    fn send(&self, pid: Pid, sig: Sig) -> Result<(), OsError>;
}

/// The time range a log search covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// From this instant until now.
    Since(UtcMicros),
    /// The most recent stretch of this length.
    Last(Duration),
}

/// One matching log record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    /// The pid in the record's header.
    pub pid: u32,
    /// When the record was logged.
    pub at: UtcMicros,
}

/// The result of one log search, with what is needed to explain it.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResult {
    /// The matching records.
    pub matches: Vec<Match>,
    /// The full argument list the search ran with.
    pub argv: Vec<String>,
    /// The raw output.
    pub output: String,
    /// How long the search took.
    pub elapsed: Duration,
}

/// Searches the unified log for the overflow warning.
pub trait LogSearch {
    /// Searches `window`, giving up after `deadline` or when `stop` is set.
    fn search(
        &self,
        window: Window,
        deadline: Duration,
        stop: Option<&AtomicBool>,
    ) -> Result<SearchResult, OsError>;
}

/// Time: a monotonic clock for intervals, the wall clock for log times.
pub trait Clock {
    /// Time since an arbitrary fixed point; never goes backwards.
    fn monotonic(&self) -> Duration;
    /// The current wall-clock time.
    fn wall(&self) -> UtcMicros;
    /// Sleeps for `d`; returns `false` early if `stop` becomes set.
    fn sleep(&self, d: Duration, stop: &AtomicBool) -> bool;
    /// Sleeps for `d`, ignoring the stop flag.
    fn sleep_uninterruptible(&self, d: Duration);
}
