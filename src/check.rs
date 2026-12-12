//! The `--check` health report.
//!
//! `check` prints one line per sub-check, as soon as that sub-check has
//! its answer, then a final `OK` or `PROBLEMS: ...` line. It only reads:
//! it takes no `Signals`, so it cannot signal anything.
//!
//! The functions that touch the traits (`check` itself) only gather
//! facts; the functions that decide what a fact means and how it is
//! worded take plain values, so they are not generic.

use crate::config::{CHECK_LOG_STALE, COOLDOWN, Config, MIN_AGE, THRESHOLD_BYTES};
use crate::logline::{Event, ParsedLine, parse_line};
use crate::restart::verify_identity;
use crate::timefmt::format_rfc3339;
use crate::traits::{Clock, JobState, Launchd, LogSearch, Procs, SearchResult, Snapshot, Window};
use crate::types::{OsError, Pid, Target, UtcMicros};
use std::io::Write;
use std::time::Duration;

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;

/// Most bytes of outside text (a command's output, a log line, another
/// process's path) echoed on one line of the report.
const MAX_DETAIL_BYTES: usize = 512;

/// Most detail lines echoed for one list (launchctl lines, matches).
const MAX_DETAIL_LINES: usize = 20;

/// How far back the warning search looks. Must equal
/// `config::CHECK_WARNING_WINDOW` (`10m`); a test pins that.
const WARNING_LAST: Duration = Duration::from_secs(600);

/// Hint for a watchdog job that is not loaded or not running.
const JOB_HINT: &str =
    "turn it on in System Settings → General → Login Items & Extensions, or reinstall";

/// Hint for a watchdog log that is unreadable, empty or stale.
const LOG_HINT: &str = "check the watchdog job line above";

/// Hint for a footprint (or path) that only root can read.
const SUDO_HINT: &str = "run with sudo";

/// The adapters `--check` reads from. There is deliberately no
/// `Signals` here.
pub struct CheckDeps<'a, L: Launchd, P: Procs, G: LogSearch, C: Clock> {
    /// Reads launchd job state.
    pub launchd: &'a L,
    /// Reads process facts.
    pub procs: &'a P,
    /// Searches the unified log.
    pub search: &'a G,
    /// The wall clock.
    pub clock: &'a C,
}

/// One sub-check's result, ready to print.
struct Section {
    /// The name shown before the colon; also used in `PROBLEMS:`.
    name: &'static str,
    /// Whether the sub-check passed.
    ok: bool,
    /// The text after the name.
    value: String,
    /// Advice printed under a failed sub-check, always.
    hints: Vec<String>,
    /// Extra lines printed under the sub-check in `--verbose` mode only.
    details: Vec<String>,
}

impl Section {
    fn new(name: &'static str, ok: bool, value: String) -> Section {
        Section {
            name,
            ok,
            value,
            hints: Vec::new(),
            details: Vec::new(),
        }
    }

    /// A failed sub-check whose value is `error: <why>`, with the
    /// error's own hint if it has one.
    fn failed_with(name: &'static str, error: &OsError) -> Section {
        let mut section =
            Section::new(name, false, format!("error: {}", shown(&error.to_string())));
        section.hints.extend(error.hint().map(str::to_owned));
        section
    }

    /// Prints the sub-check line, its hints and (when `verbose`) its
    /// details, flushing after every line.
    fn print(&self, verbose: bool, out: &mut dyn Write) {
        let status = if self.ok { "OK" } else { "FAIL" };
        let label = format!("{}:", self.name);
        emit(out, &format!("{label:<14}{}  [{status}]", self.value));
        for hint in &self.hints {
            emit(out, &format!("    hint: {hint}"));
        }
        if verbose {
            for detail in &self.details {
                emit(out, &format!("    {detail}"));
            }
        }
    }
}

/// Writes one line and flushes, so the user sees it at once. Write
/// errors are ignored: a closed pipe must not stop the report's exit
/// code.
fn emit(out: &mut dyn Write, line: &str) {
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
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

/// Text from outside, made safe to echo on one line: bounded, and with
/// control characters (newlines, escapes) replaced by `?`, so it cannot
/// forge report lines or drive the terminal.
fn shown(text: &str) -> String {
    bounded(text)
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// Keeps the first [`MAX_DETAIL_LINES`] lines and says how many were left out.
fn capped(mut lines: Vec<String>) -> Vec<String> {
    if lines.len() > MAX_DETAIL_LINES {
        let more = lines.len() - MAX_DETAIL_LINES;
        lines.truncate(MAX_DETAIL_LINES);
        lines.push(format!("... and {more} more"));
    }
    lines
}

/// `3725` seconds as `1h2m`; negative values count as zero.
fn hours_minutes(secs: i64) -> String {
    let secs = secs.max(0);
    format!("{}h{}m", secs / 3600, secs % 3600 / 60)
}

/// Whole seconds from `earlier` to `now`, never negative.
fn seconds_between(earlier: UtcMicros, now: UtcMicros) -> i64 {
    (now.secs() - earlier.secs()).max(0)
}

/// `{time} (UTC)`, the label every verbose time carries.
fn utc_label(t: UtcMicros) -> String {
    format!("{} (UTC)", format_rfc3339(t))
}

/// The hint for an error reading process facts: root-only data says
/// "run with sudo"; otherwise the error's own hint, if any.
fn process_error_hint(error: &OsError) -> Option<&'static str> {
    match error {
        OsError::Errno { errno, .. } if *errno == libc::EPERM || *errno == libc::EACCES => {
            Some(SUDO_HINT)
        }
        _ => error.hint(),
    }
}

/// `launchctl: <line>` for each parsed line, capped.
fn launchctl_details(job: &JobState) -> Vec<String> {
    capped(
        job.raw
            .iter()
            .map(|line| format!("launchctl: {}", shown(line)))
            .collect(),
    )
}

/// The watchdog's own log, read once: every parseable line, with the
/// text it came from.
struct LogView<'a> {
    parsed: Vec<(&'a str, ParsedLine)>,
    total: usize,
}

impl<'a> LogView<'a> {
    fn new(text: &'a str) -> LogView<'a> {
        LogView {
            parsed: text
                .lines()
                .filter_map(|line| parse_line(line).map(|p| (line, p)))
                .collect(),
            total: text.lines().count(),
        }
    }

    /// The time of the newest parseable line.
    fn newest(&self) -> Option<UtcMicros> {
        self.parsed.iter().map(|(_, p)| p.at).max()
    }

    /// The newest `restart` line and what it says.
    fn last_restart(&self) -> Option<&(&'a str, ParsedLine)> {
        self.parsed
            .iter()
            .filter(|(_, p)| p.event == Event::Restart)
            .max_by_key(|(_, p)| p.at)
    }
}

/// The sub-check for the watchdog's own launchd job.
fn job_section(job: &Result<JobState, OsError>) -> Section {
    const NAME: &str = "watchdog job";
    let job = match job {
        Ok(job) => job,
        Err(error) => return Section::failed_with(NAME, error),
    };
    let last_exit = job.last_exit.as_deref().map_or("none".to_owned(), shown);
    let mut section = match (job.loaded, job.pid) {
        (false, _) => Section::new(NAME, false, "not loaded".to_owned()),
        (true, None) => Section::new(
            NAME,
            false,
            format!("loaded but not running last_exit={last_exit}"),
        ),
        (true, Some(pid)) => Section::new(
            NAME,
            true,
            format!("running pid={pid} last_exit={last_exit}"),
        ),
    };
    if !section.ok {
        section.hints.push(JOB_HINT.to_owned());
    }
    section.details = launchctl_details(job);
    section
}

/// The sub-check for the watchdog's own log file.
fn log_section(view: &Result<LogView<'_>, &OsError>, now: UtcMicros) -> Section {
    const NAME: &str = "watchdog log";
    let view = match view {
        Ok(view) => view,
        Err(error) => {
            let mut section = Section::new(
                NAME,
                false,
                format!("unreadable: {}", shown(&error.to_string())),
            );
            section.hints.push(LOG_HINT.to_owned());
            return section;
        }
    };
    let mut section = match view.newest() {
        None => Section::new(NAME, false, "no parseable line".to_owned()),
        Some(newest) => {
            let age = seconds_between(newest, now);
            let stale = u64::try_from(age).unwrap_or(0) > CHECK_LOG_STALE.as_secs();
            let mut section = Section::new(
                NAME,
                !stale,
                format!("newest line {} ago", hours_minutes(age)),
            );
            section
                .details
                .push(format!("newest line: {}", utc_label(newest)));
            section
        }
    };
    if !section.ok {
        section.hints.push(LOG_HINT.to_owned());
    }
    section.details.push(format!(
        "lines read: {} parsed of {}",
        view.parsed.len(),
        view.total
    ));
    section
}

/// What the verbose identity check found.
fn identity_detail(identity: Option<&Result<(), String>>, start_known: bool) -> Option<String> {
    match (identity, start_known) {
        (Some(Ok(())), _) => Some(
            "identity: OK (launchd pid, executable path, start time and uid all match)".to_owned(),
        ),
        (Some(Err(reason)), _) => Some(format!("identity: FAIL {}", shown(reason))),
        (None, false) => Some("identity: not verified (start time unavailable)".to_owned()),
        // Quiet mode: the identity was not checked and is not printed.
        (None, true) => None,
    }
}

/// `{label}: {value}`, or `{label}: unavailable ({why})`.
fn fact_detail<T>(label: &str, fact: &Result<T, OsError>, show: impl Fn(&T) -> String) -> String {
    match fact {
        Ok(value) => format!("{label}: {}", show(value)),
        Err(error) => format!("{label}: unavailable ({})", shown(&error.to_string())),
    }
}

/// Verbose lines about the fseventsd process itself.
fn process_details(
    snapshot: &Snapshot,
    identity: Option<&Result<(), String>>,
    now: UtcMicros,
) -> Vec<String> {
    let mut details = Vec::new();
    details.extend(identity_detail(identity, snapshot.start.is_ok()));
    details.push(fact_detail("started", &snapshot.start, |t| utc_label(*t)));
    details.push(fact_detail("executable", &snapshot.exe_path, |path| {
        shown(&String::from_utf8_lossy(path))
    }));
    details.push(fact_detail("uid", &snapshot.uid, u32::to_string));
    details.push(match &snapshot.start {
        Err(_) => "minimum age: unknown (start time unavailable)".to_owned(),
        Ok(start) => {
            let age = seconds_between(*start, now);
            let verdict = if u64::try_from(age).unwrap_or(0) >= MIN_AGE.as_secs() {
                "a restart would be allowed"
            } else {
                "the watchdog would not restart it yet"
            };
            format!(
                "minimum age: {age} s old, needs {} s; {verdict}",
                MIN_AGE.as_secs()
            )
        }
    });
    details
}

/// The sub-check for the running fseventsd: is it there, and is it the
/// real one?
fn fseventsd_section(
    cfg: &Config,
    job: &Result<JobState, OsError>,
    pid_and_snapshot: Option<(Pid, &Snapshot)>,
    identity: Option<&Result<(), String>>,
    now: UtcMicros,
) -> Section {
    const NAME: &str = "fseventsd";
    let job = match job {
        Ok(job) => job,
        Err(error) => return Section::failed_with(NAME, error),
    };
    let Some((pid, snapshot)) = pid_and_snapshot else {
        let mut section = Section::new(NAME, false, "not running".to_owned());
        section.details = launchctl_details(job);
        return section;
    };
    let age = match &snapshot.start {
        Ok(start) => hours_minutes(seconds_between(*start, now)),
        Err(_) => "?".to_owned(),
    };
    let mut section = Section::new(NAME, true, format!("pid={pid} age={age}"));
    match &snapshot.exe_path {
        Ok(path) if path == cfg.fseventsd_path.as_bytes() => {}
        Ok(path) => {
            section.ok = false;
            section.hints.push(format!(
                "the executable is {}, expected {}",
                shown(&String::from_utf8_lossy(path)),
                cfg.fseventsd_path
            ));
        }
        Err(error) => {
            section.ok = false;
            let mut hint = format!(
                "cannot read the executable path ({})",
                shown(&error.to_string())
            );
            if let Some(advice) = process_error_hint(error) {
                hint.push_str("; ");
                hint.push_str(advice);
            }
            section.hints.push(hint);
        }
    }
    // The identity check (verbose mode) looks at more than the path:
    // launchd's pid again, the start time and the uid. If it fails,
    // the watchdog would refuse to restart this process, so the report
    // must not end in OK.
    if let Some(Err(reason)) = identity {
        section.ok = false;
        section.hints.push(format!(
            "the identity check failed ({}); the watchdog would not restart this process",
            shown(reason)
        ));
    }
    section.details = launchctl_details(job);
    section
        .details
        .extend(process_details(snapshot, identity, now));
    section
}

/// The sub-check for fseventsd's memory footprint.
fn footprint_section(snapshot: Option<&Snapshot>) -> Section {
    const NAME: &str = "footprint";
    let Some(snapshot) = snapshot else {
        return Section::new(
            NAME,
            false,
            "unavailable: no fseventsd process to read".to_owned(),
        );
    };
    match &snapshot.footprint {
        Err(error) => {
            let mut section =
                Section::new(NAME, false, format!("error: {}", shown(&error.to_string())));
            section
                .hints
                .extend(process_error_hint(error).map(str::to_owned));
            section
        }
        Ok(bytes) => {
            let mib = bytes >> 20;
            let over = *bytes > THRESHOLD_BYTES;
            let value = if over {
                format!(
                    "{mib} MiB (over 1 GiB; the watchdog restarts it after two readings over 1 GiB)"
                )
            } else {
                format!("{mib} MiB")
            };
            let mut section = Section::new(NAME, !over, value);
            let fraction = *bytes as f64 / THRESHOLD_BYTES as f64;
            section.details.push(format!(
                "bytes: {bytes} ({fraction:.3} of the 1 GiB threshold)"
            ));
            section
        }
    }
}

/// Verbose lines about one log search.
fn search_details(cfg: &Config, result: &SearchResult) -> Vec<String> {
    let mut details = vec![
        format!(
            "command: {}",
            shown(&format!("{} {}", cfg.log, result.argv.join(" ")))
        ),
        format!("elapsed: {:.1} s", result.elapsed.as_secs_f64()),
    ];
    if result.output.is_empty() {
        details.push("output: (empty)".to_owned());
    } else {
        details.push(format!("output ({} bytes):", result.output.len()));
        let lines = bounded(&result.output)
            .lines()
            .map(|line| format!("  {}", shown(line)))
            .collect();
        details.extend(capped(lines));
    }
    details.extend(capped(
        result
            .matches
            .iter()
            .map(|m| format!("match: pid={} at {}", m.pid, utc_label(m.at)))
            .collect(),
    ));
    details
}

/// The sub-check for a recent overflow warning from the running fseventsd.
fn warning_section(
    cfg: &Config,
    result: &Result<SearchResult, OsError>,
    current: Option<Pid>,
) -> Section {
    const NAME: &str = "warning";
    let result = match result {
        Ok(result) => result,
        Err(error) => return Section::failed_with(NAME, error),
    };
    let ours: Vec<UtcMicros> = result
        .matches
        .iter()
        .filter(|m| Some(m.pid) == current.map(Pid::get))
        .map(|m| m.at)
        .collect();
    let old = result.matches.len() - ours.len();
    let mut section = match ours.iter().max() {
        Some(latest) => Section::new(
            NAME,
            false,
            format!(
                "{} for the current process, latest {}; the watchdog acts within 2 min unless in cooldown",
                ours.len(),
                format_rfc3339(*latest)
            ),
        ),
        None if old > 0 => Section::new(
            NAME,
            true,
            format!("none for the current process (old process, matches: {old})"),
        ),
        None => Section::new(
            NAME,
            true,
            format!("none in the last {} min", WARNING_LAST.as_secs() / 60),
        ),
    };
    section.details = search_details(cfg, result);
    section
}

/// The sub-check for the most recent restart, read from the log. It
/// never fails: it is information, not health.
fn last_restart_section(view: &Result<LogView<'_>, &OsError>, now: UtcMicros) -> Section {
    const NAME: &str = "last restart";
    let found = view.as_ref().ok().and_then(LogView::last_restart);
    let Some((source, restart)) = found else {
        return Section::new(NAME, true, "none in log".to_owned());
    };
    let reason = restart
        .fields
        .iter()
        .find(|(key, _)| key == "reason")
        .map_or("?".to_owned(), |(_, value)| shown(value));
    let cooldown = i64::try_from(COOLDOWN.as_secs()).unwrap_or(i64::MAX);
    let left = (cooldown - seconds_between(restart.at, now)).max(0);
    let minutes = (left + 59) / 60;
    let mut section = Section::new(
        NAME,
        true,
        format!(
            "{} reason={reason} cooldown_left≈{minutes}m (from log; an estimate)",
            format_rfc3339(restart.at)
        ),
    );
    section.details = vec![
        format!("restart time: {}", utc_label(restart.at)),
        format!("source line: {}", shown(source)),
    ];
    section
}

/// Runs every sub-check, prints the report to `out` and returns the
/// exit code: 0 when everything is OK, 1 when at least one sub-check
/// failed.
///
/// `log_text` is the watchdog's own log file as the caller read it.
/// With `verbose`, detail lines are printed under each sub-check.
pub fn check<L: Launchd, P: Procs, G: LogSearch, C: Clock>(
    cfg: &Config,
    deps: &CheckDeps<'_, L, P, G, C>,
    log_text: Result<String, OsError>,
    verbose: bool,
    out: &mut impl Write,
) -> i32 {
    let now = deps.clock.wall();
    let mut problems: Vec<&'static str> = Vec::new();
    let mut report = |section: Section, out: &mut dyn Write| {
        section.print(verbose, out);
        if !section.ok {
            problems.push(section.name);
        }
    };

    report(job_section(&deps.launchd.job(cfg.own_label)), out);

    let view = log_text.as_ref().map(|text| LogView::new(text));
    report(log_section(&view, now), out);

    let fseventsd_job = deps.launchd.job(cfg.fseventsd_label);
    let pid = fseventsd_job.as_ref().ok().and_then(|job| job.pid);
    let snapshot = pid.map(|pid| deps.procs.snapshot(pid));
    let identity = match (verbose, pid, snapshot.as_ref().map(|s| &s.start)) {
        (true, Some(pid), Some(Ok(start))) => Some(verify_identity(
            cfg,
            deps.launchd,
            deps.procs,
            &Target { pid, start: *start },
        )),
        _ => None,
    };
    let pid_and_snapshot = pid.zip(snapshot.as_ref());
    report(
        fseventsd_section(
            cfg,
            &fseventsd_job,
            pid_and_snapshot,
            identity.as_ref(),
            now,
        ),
        out,
    );
    report(footprint_section(snapshot.as_ref()), out);

    emit(
        out,
        &format!(
            "    searching the log (up to {} s)...",
            cfg.log_deadline.as_secs()
        ),
    );
    let search = deps
        .search
        .search(Window::Last(WARNING_LAST), cfg.log_deadline, None);
    report(warning_section(cfg, &search, pid), out);

    report(last_restart_section(&view, now), out);

    if problems.is_empty() {
        emit(out, "OK");
        0
    } else {
        emit(out, &format!("PROBLEMS: {}", problems.join(", ")));
        1
    }
}
