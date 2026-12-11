//! Searches the unified log with `log show`.
//!
//! Output is read in `--style compact` with `--timezone UTC`. A record
//! starts with a header: `<timestamp> <type> <process>[<pid>:<tid>] ...`.
//! The pid always comes from that header, never from the message text.

use crate::config::{Config, MIN_WINDOW, WINDOW_OVERLAP};
use crate::runner;
use crate::timefmt::{format_start_arg, parse_compact};
use crate::traits::{LogSearch, Match, SearchResult, Window};
use crate::types::{OsError, UtcMicros};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Length of the compact timestamp `YYYY-MM-DD HH:MM:SS.mmm`.
const TIMESTAMP_LEN: usize = 23;

/// The parts of a record header the watchdog uses.
struct Header<'a> {
    /// The process name, which may contain spaces.
    name: &'a str,
    /// The process id from `[pid:tid]`.
    pid: u32,
    /// When the record was logged.
    at: UtcMicros,
}

/// Reads a record header, or `None` if `line` is not one.
///
/// Shape: `<timestamp> <type 1-2 chars><spaces><name>[<digits>:<hex>]`,
/// then end of line or a space. The first `[` that forms a valid
/// `[pid:tid]` token ends the name.
fn parse_header(line: &str) -> Option<Header<'_>> {
    let at = parse_compact(line.get(..TIMESTAMP_LEN)?)?;
    let rest = line[TIMESTAMP_LEN..].strip_prefix(' ')?;
    let (kind, rest) = rest.split_once(' ')?;
    if !(1..=2).contains(&kind.len()) {
        return None;
    }
    let rest = rest.trim_start_matches(' ');
    let (name, pid) = rest
        .match_indices('[')
        .find_map(|(i, _)| process_token(rest, i))?;
    Some(Header { name, pid, at })
}

/// Tries to read `name[pid:tid]` where the `[` is at byte `open` of `rest`.
fn process_token(rest: &str, open: usize) -> Option<(&str, u32)> {
    let name = &rest[..open];
    let (inner, after) = rest[open + 1..].split_once(']')?;
    let (pid, tid) = inner.split_once(':')?;
    let well_formed = !name.is_empty()
        && (after.is_empty() || after.starts_with(' '))
        && pid.bytes().all(|b| b.is_ascii_digit())
        && !tid.is_empty()
        && tid.bytes().all(|b| b.is_ascii_hexdigit());
    if !well_formed {
        return None;
    }
    Some((name, pid.parse().ok()?))
}

/// Whether `line` starts a log record (see `parse_header`).
pub fn is_record_header(line: &str) -> bool {
    parse_header(line).is_some()
}

/// Collects the records of process `image` from `log show` output.
///
/// Header lines, filter notices and continuation lines are ignored.
pub fn parse_records(out: &str, image: &str) -> Vec<Match> {
    out.lines()
        .filter_map(parse_header)
        .filter(|h| h.name == image)
        .map(|h| Match {
            pid: h.pid,
            at: h.at,
        })
        .collect()
}

/// The `log show` arguments for `window` and `predicate`.
pub fn build_args(window: &Window, predicate: &str) -> Vec<String> {
    let mut args: Vec<String> = ["show", "--style", "compact", "--timezone", "UTC"]
        .map(str::to_owned)
        .to_vec();
    match window {
        Window::Since(t) => {
            args.push("--start".to_owned());
            args.push(format_start_arg(*t));
        }
        Window::Last(d) => {
            args.push("--last".to_owned());
            args.push(format!("{}s", d.as_secs()));
        }
    }
    args.push("--predicate".to_owned());
    args.push(predicate.to_owned());
    args
}

/// Where the next poll's search window starts.
///
/// `max(target_start, min(last_success - overlap, now - minimum window))`:
/// it overlaps the last successful search, is at least the minimum window
/// wide, and never reaches back before the current fseventsd started. With
/// no earlier success the overlap rule counts from `now`.
pub fn poll_since(
    now: UtcMicros,
    last_success: Option<UtcMicros>,
    target_start: UtcMicros,
) -> UtcMicros {
    let micros = |d: Duration| i64::try_from(d.as_micros()).unwrap_or(i64::MAX);
    let from_last = last_success.map_or(now.0, |t| t.0 - micros(WINDOW_OVERLAP));
    let widest = now.0 - micros(MIN_WINDOW);
    UtcMicros(target_start.0.max(from_last.min(widest)))
}

/// The real `LogSearch`, running `cfg.log`.
pub struct RealLogSearch<'a> {
    /// Paths and the output cap.
    pub cfg: &'a Config,
    /// The `log show` predicate.
    pub predicate: &'a str,
    /// The process basename records must carry.
    pub image: &'a str,
}

impl LogSearch for RealLogSearch<'_> {
    fn search(
        &self,
        window: Window,
        deadline: Duration,
        stop: Option<&AtomicBool>,
    ) -> Result<SearchResult, OsError> {
        let argv = build_args(&window, self.predicate);
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        let out = runner::run(self.cfg.log, &args, deadline, self.cfg.output_cap, stop)?;
        if out.status != 0 {
            return Err(OsError::Exit {
                cmd: "log",
                code: out.status,
                stderr: out.stderr.trim().to_owned(),
            });
        }
        Ok(SearchResult {
            matches: parse_records(&out.stdout, self.image),
            argv,
            output: out.stdout,
            elapsed: out.elapsed,
        })
    }
}

#[cfg(test)]
#[path = "logsearch_tests.rs"]
mod tests;
