//! Core value types shared by every module: process ids, timestamps,
//! signals and the common OS error type.

use std::fmt;

/// A process id that is safe to signal: greater than 1 and fits in an `i32`.
///
/// Rejecting 0 and 1 (and negatives) means a bug can never turn a `kill`
/// into "signal my whole process group" or "signal init".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pid(u32);

impl Pid {
    /// Returns a `Pid` for `raw`, or `None` unless `1 < raw <= i32::MAX`.
    pub fn new(raw: i64) -> Option<Pid> {
        if raw > 1 && raw <= i64::from(i32::MAX) {
            u32::try_from(raw).ok().map(Pid)
        } else {
            None
        }
    }

    /// The raw process id.
    pub fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for Pid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A wall-clock time in microseconds since the Unix epoch (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UtcMicros(pub i64);

impl UtcMicros {
    /// Whole seconds since the epoch, rounded toward negative infinity.
    pub fn secs(self) -> i64 {
        self.0.div_euclid(1_000_000)
    }
}

/// One specific run of a process: the pid plus when it started.
///
/// The start time guards against pid reuse: a recycled pid has a
/// different `start`, so the two compare unequal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub pid: Pid,
    pub start: UtcMicros,
}

/// The signals the watchdog sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sig {
    Term,
    Kill,
}

/// Errors from talking to the operating system or its tools.
#[derive(Debug, Clone, PartialEq)]
pub enum OsError {
    /// A system call failed with `errno`.
    Errno { op: &'static str, errno: i32 },
    /// A child command could not be started.
    Spawn { cmd: &'static str, errno: i32 },
    /// A child command ran past its deadline.
    Timeout { cmd: &'static str },
    /// A child command wrote more output than allowed.
    OutputCapped { cmd: &'static str },
    /// A child command exited unsuccessfully.
    Exit {
        cmd: &'static str,
        code: i32,
        stderr: String,
    },
    /// Output could not be understood.
    Parse { what: &'static str, detail: String },
}

impl OsError {
    /// A one-line suggestion for the operator, where one exists.
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            OsError::Errno { errno, .. } if *errno == libc::EPERM || *errno == libc::EACCES => {
                Some(
                    "the watchdog must run as root: run it with sudo, or reinstall it from https://dsifry.github.io/fseventsd-watchdog/",
                )
            }
            OsError::Timeout { .. } => Some("the system may be overloaded; it will retry"),
            _ => None,
        }
    }
}

impl fmt::Display for OsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OsError::Errno { op, errno } => write!(f, "{op} failed: errno {errno}"),
            OsError::Spawn { cmd, errno } => write!(f, "cannot start {cmd}: errno {errno}"),
            OsError::Timeout { cmd } => write!(f, "{cmd} timed out"),
            OsError::OutputCapped { cmd } => write!(f, "{cmd} output exceeded the size cap"),
            OsError::Exit { cmd, code, stderr } => {
                write!(f, "{cmd} exited with code {code}: {stderr}")
            }
            OsError::Parse { what, detail } => write!(f, "cannot parse {what}: {detail}"),
        }
    }
}

impl std::error::Error for OsError {}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
