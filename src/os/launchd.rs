//! Reads launchd job state with `launchctl print system/<label>`.
//!
//! `launchctl print` output is documented as "NOT API", so the parser
//! reads only the two top-level lines it needs and ignores the rest.

use crate::config::Config;
use crate::runner;
use crate::traits::{JobState, Launchd};
use crate::types::{OsError, Pid};
use std::sync::atomic::AtomicBool;

/// `launchctl` exit status for "Could not find service".
const NOT_FOUND: i32 = 113;

/// Top-level (one tab) line with the running instance's pid.
const PID_PREFIX: &str = "\tpid = ";

/// Top-level (one tab) line with the previous instance's exit status.
const LAST_EXIT_PREFIX: &str = "\tlast exit code = ";

/// Interprets `launchctl print` output and exit status.
///
/// - status 113 → the job is not loaded;
/// - any other non-zero status → `Exit`;
/// - status 0 → loaded; `pid` from the top-level `\tpid = N` line (none
///   means "between instances"), `last_exit` from `\tlast exit code = ...`.
///   Nested lines (two or more tabs) are ignored. A pid that is not a
///   number greater than 1 → `Parse`.
pub fn parse_job(stdout: &str, status: i32) -> Result<JobState, OsError> {
    let mut job = JobState {
        loaded: false,
        pid: None,
        last_exit: None,
        raw: Vec::new(),
    };
    match status {
        0 => job.loaded = true,
        NOT_FOUND => return Ok(job),
        code => {
            return Err(OsError::Exit {
                cmd: "launchctl",
                code,
                stderr: String::new(),
            });
        }
    }
    for line in stdout.lines() {
        if let Some(value) = line.strip_prefix(PID_PREFIX) {
            job.pid = Some(parse_pid(value)?);
            job.raw.push(line.trim().to_owned());
        } else if let Some(value) = line.strip_prefix(LAST_EXIT_PREFIX) {
            job.last_exit = Some(value.to_owned());
            job.raw.push(line.trim().to_owned());
        }
    }
    Ok(job)
}

/// Parses the value of a `pid = ` line into a signal-safe `Pid`.
fn parse_pid(value: &str) -> Result<Pid, OsError> {
    value
        .parse::<i64>()
        .ok()
        .and_then(Pid::new)
        .ok_or_else(|| OsError::Parse {
            what: "launchctl pid",
            detail: value.to_owned(),
        })
}

/// The real `Launchd`, running `cfg.launchctl`.
pub struct RealLaunchd<'a> {
    /// Paths and deadlines.
    pub cfg: &'a Config,
    /// Raised on SIGTERM; interrupts a running `launchctl`.
    pub stop: &'a AtomicBool,
}

impl Launchd for RealLaunchd<'_> {
    fn job(&self, label: &str) -> Result<JobState, OsError> {
        let target = format!("system/{label}");
        let out = runner::run(
            self.cfg.launchctl,
            &["print", &target],
            self.cfg.launchctl_deadline,
            self.cfg.output_cap,
            Some(self.stop),
        )?;
        let mut result = parse_job(&out.stdout, out.status);
        if let Err(OsError::Exit { stderr, .. }) = &mut result {
            *stderr = out.stderr.trim().to_owned();
        }
        result
    }
}

#[cfg(test)]
#[path = "launchd_tests.rs"]
mod tests;
