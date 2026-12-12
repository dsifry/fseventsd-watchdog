//! The guarded restart sequence: the only code that signals fseventsd.
//!
//! Order of events (spec "Restart sequence" and "Stopping"):
//!
//! 1. Check identity. On any doubt: log `skip reason=identity`, signal
//!    nothing.
//! 2. Has the watchdog been asked to stop? Then give up: log nothing,
//!    signal nothing.
//! 3. Log `restart`, then send SIGTERM.
//! 4. Wait up to 10 s for that same process to exit.
//! 5. Not known to have exited? Check identity again, send SIGKILL,
//!    wait up to 5 s.
//! 6. Ask launchd once a second for a new instance (another pid, or the
//!    same pid with another start time), within 50 s of SIGTERM.
//!
//! After SIGTERM the sequence always runs to the end: it only uses the
//! clock's non-interruptible sleep, the caller passes a `Launchd` that
//! ignores the stop flag, and the stop flag is not read again.

use crate::config::{
    Config, POST_SIGTERM_BUDGET, RELAUNCH_POLL, SIGKILL_WAIT, SIGTERM_POLL, SIGTERM_WAIT,
};
use crate::logline::{Event, Level, LogLine, write_line};
use crate::traits::{Clock, Launchd, Procs, Signals};
use crate::types::{OsError, Pid, Sig, Target};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[cfg(test)]
#[path = "restart_tests.rs"]
mod tests;

/// Most bytes of outside text (a command's stderr, another process's
/// path) copied into one log value or abort reason.
const MAX_DETAIL_BYTES: usize = 512;

/// The user fseventsd runs as: root.
const FSEVENTSD_UID: u32 = 0;

/// Hint logged when fseventsd has not come back.
const RELAUNCH_HINT: &str =
    "launchd normally relaunches it within seconds; if this persists, reboot";

/// How a restart attempt ended.
#[derive(Debug, Clone, PartialEq)]
pub enum RestartOutcome {
    /// launchd started a new fseventsd.
    Relaunched {
        /// The new instance's pid.
        new_pid: Pid,
        /// Time from SIGTERM until the new pid was seen.
        after: Duration,
    },
    /// SIGTERM was sent but no new instance appeared in time.
    NotBack,
    /// An identity check failed, so the sequence stopped.
    Aborted {
        /// Which check failed and why; starts with the field's name.
        reason: String,
        /// `false`: stopped before SIGTERM, nothing was signalled.
        /// `true`: stopped before SIGKILL, after SIGTERM had been sent.
        term_sent: bool,
    },
    /// Sending a signal failed.
    SignalFailed {
        /// The signal that could not be sent. `Term`: nothing reached
        /// fseventsd. `Kill`: SIGTERM had been delivered before.
        signal: Sig,
        /// Why `kill` failed.
        error: OsError,
    },
    /// The watchdog was asked to stop before SIGTERM was sent, so the
    /// attempt was dropped: nothing was signalled and nothing logged.
    Abandoned,
}

impl RestartOutcome {
    /// Whether a SIGTERM was attempted, delivered or not. The caller
    /// starts the cooldown and counts the attempt toward the rate
    /// warning only when this is true.
    pub fn sent_term(&self) -> bool {
        match self {
            RestartOutcome::Relaunched { .. }
            | RestartOutcome::NotBack
            | RestartOutcome::SignalFailed { .. } => true,
            RestartOutcome::Aborted { term_sent, .. } => *term_sent,
            RestartOutcome::Abandoned => false,
        }
    }

    /// Whether SIGTERM actually reached fseventsd: `kill` accepted it.
    /// False when the send itself failed, and when it was never tried.
    /// What happened afterwards (a failed SIGKILL, no relaunch) does
    /// not change the answer. The caller settles a pending warning only
    /// when this is true.
    pub fn term_delivered(&self) -> bool {
        match self {
            RestartOutcome::Relaunched { .. } | RestartOutcome::NotBack => true,
            RestartOutcome::SignalFailed { signal, .. } => *signal == Sig::Kill,
            RestartOutcome::Aborted { term_sent, .. } => *term_sent,
            RestartOutcome::Abandoned => false,
        }
    }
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

/// Builds an identity failure reason: the field's name, then why.
fn field_reason(field: &str, why: impl std::fmt::Display) -> String {
    bounded(&format!("{field}: {why}"))
}

/// Confirms that `t` is still the fseventsd launchd is running.
///
/// Reads everything afresh and requires all of:
/// - launchd's pid for `cfg.fseventsd_label` is `t.pid`;
/// - the process's executable is exactly `cfg.fseventsd_path`;
/// - its start time is `t.start` (so the pid was not reused);
/// - it runs as root.
///
/// A value that cannot be read counts as a failure. The error text
/// names the field first (`launchd`, `pid`, `exe_path`, `start`, `uid`)
/// and is bounded in length.
pub fn verify_identity(
    cfg: &Config,
    l: &impl Launchd,
    p: &impl Procs,
    t: &Target,
) -> Result<(), String> {
    let job = l
        .job(cfg.fseventsd_label)
        .map_err(|e| field_reason("launchd", e))?;
    match job.pid {
        Some(pid) if pid == t.pid => {}
        Some(other) => {
            return Err(field_reason(
                "pid",
                format_args!("launchd reports {other}, target is {}", t.pid),
            ));
        }
        None => {
            return Err(field_reason(
                "pid",
                format_args!("launchd reports no running instance, target is {}", t.pid),
            ));
        }
    }

    let snapshot = p.snapshot(t.pid);

    let exe_path = snapshot.exe_path.map_err(|e| field_reason("exe_path", e))?;
    if exe_path != cfg.fseventsd_path.as_bytes() {
        let actual = String::from_utf8_lossy(&exe_path);
        return Err(field_reason(
            "exe_path",
            format_args!("{actual} is not {}", cfg.fseventsd_path),
        ));
    }

    let start = snapshot.start.map_err(|e| field_reason("start", e))?;
    if start != t.start {
        return Err(field_reason(
            "start",
            format_args!(
                "process started at {} us, target at {} us",
                start.0, t.start.0
            ),
        ));
    }

    let uid = snapshot.uid.map_err(|e| field_reason("uid", e))?;
    if uid != FSEVENTSD_UID {
        return Err(field_reason(
            "uid",
            format_args!("process runs as uid {uid}, not {FSEVENTSD_UID}"),
        ));
    }

    Ok(())
}

/// Everything [`restart`] needs from the outside world.
pub struct RestartCtx<'a, L: Launchd, P: Procs, S: Signals, C: Clock> {
    /// Paths, labels and deadlines.
    pub cfg: &'a Config,
    /// Reads launchd job state. Must ignore the stop flag, so that a
    /// restart already under way is not cut short.
    pub launchd: &'a L,
    /// Reads process facts.
    pub procs: &'a P,
    /// Sends signals.
    pub signals: &'a S,
    /// Time and sleeping.
    pub clock: &'a C,
    /// The daemon's real stop flag (raised on SIGTERM), not the
    /// never-set one behind `launchd`. Read once, right after the first
    /// identity check: if it is raised by then, nothing is signalled.
    /// After SIGTERM it is not read again.
    pub stop: &'a AtomicBool,
}

/// Restarts the fseventsd instance `t`, if it is still the one launchd
/// is running, and reports how that went.
///
/// `reason` (why the caller wants a restart) and `footprint` (bytes, if
/// known) are only written to the `restart` log line. That line is
/// written immediately before SIGTERM and at no other time.
pub fn restart<L: Launchd, P: Procs, S: Signals, C: Clock>(
    ctx: &RestartCtx<'_, L, P, S, C>,
    t: &Target,
    reason: &str,
    footprint: Option<u64>,
    log: &mut impl Write,
) -> RestartOutcome {
    if let Err(why) = verify_identity(ctx.cfg, ctx.launchd, ctx.procs, t) {
        return abort(ctx, log, why, false);
    }

    // The identity check can take as long as one `launchctl` call, and
    // a stop request does not interrupt it. If one arrived before or
    // during it, SIGTERM has not been sent, so the attempt is dropped
    // here: no `restart` line, no signal. This is the last point at
    // which a stop request is honoured.
    if ctx.stop.load(Ordering::SeqCst) {
        return RestartOutcome::Abandoned;
    }

    let line = LogLine::new(ctx.clock.wall(), Level::Info, Event::Restart)
        .kv("reason", reason)
        .kv("pid", t.pid)
        .kv("footprint_mib", mebibytes(footprint));
    write_line(log, &line);
    let term_at = ctx.clock.monotonic();
    if let Err(error) = ctx.signals.send(t.pid, Sig::Term) {
        return signal_failed(ctx, log, t, Sig::Term, error);
    }

    // From here on: non-interruptible sleeps only.
    let mut sigkill = false;
    if !wait_for_exit(ctx, t, SIGTERM_WAIT) {
        if let Err(why) = verify_identity(ctx.cfg, ctx.launchd, ctx.procs, t) {
            return abort(ctx, log, why, true);
        }
        if let Err(error) = ctx.signals.send(t.pid, Sig::Kill) {
            return signal_failed(ctx, log, t, Sig::Kill, error);
        }
        sigkill = true;
        // Whether or not it is gone after this wait, the next step is
        // the same: see what launchd says.
        wait_for_exit(ctx, t, SIGKILL_WAIT);
    }

    await_relaunch(ctx, t, term_at, sigkill, log)
}

/// The footprint in whole MiB for the log, or `?` when unknown.
fn mebibytes(footprint: Option<u64>) -> String {
    match footprint {
        Some(bytes) => (bytes >> 20).to_string(),
        None => "?".to_owned(),
    }
}

/// Logs why nothing (more) is signalled and builds the outcome.
fn abort<L: Launchd, P: Procs, S: Signals, C: Clock>(
    ctx: &RestartCtx<'_, L, P, S, C>,
    log: &mut impl Write,
    reason: String,
    term_sent: bool,
) -> RestartOutcome {
    let line = LogLine::new(ctx.clock.wall(), Level::Warn, Event::Skip)
        .kv("reason", "identity")
        .kv("detail", &reason)
        .kv("term_sent", term_sent);
    write_line(log, &line);
    RestartOutcome::Aborted { reason, term_sent }
}

/// Logs a failed `kill` (as `what=sigterm` or `what=sigkill`) and
/// builds the outcome.
fn signal_failed<L: Launchd, P: Procs, S: Signals, C: Clock>(
    ctx: &RestartCtx<'_, L, P, S, C>,
    log: &mut impl Write,
    t: &Target,
    signal: Sig,
    error: OsError,
) -> RestartOutcome {
    let what = match signal {
        Sig::Term => "sigterm",
        Sig::Kill => "sigkill",
    };
    let line = LogLine::new(ctx.clock.wall(), Level::Error, Event::Error)
        .kv("what", what)
        .kv("pid", t.pid)
        .kv("detail", bounded(&error.to_string()))
        .hint(error.hint());
    write_line(log, &line);
    RestartOutcome::SignalFailed { signal, error }
}

/// Whether the target is known to have exited: its pid is gone, or a
/// fresh snapshot shows the pid now belongs to a process with another
/// start time (a reused pid).
///
/// A start time that cannot be read proves neither: the answer is
/// `false`, and the caller asks again. It is never taken for an exit
/// (a live fseventsd that ignores SIGTERM would then escape SIGKILL),
/// and never for "still our target" either: before SIGKILL the full
/// identity check runs, and that fails on an unreadable start time.
fn has_exited<L: Launchd, P: Procs, S: Signals, C: Clock>(
    ctx: &RestartCtx<'_, L, P, S, C>,
    t: &Target,
) -> bool {
    !ctx.procs.is_alive(t.pid)
        || matches!(ctx.procs.snapshot(t.pid).start, Ok(start) if start != t.start)
}

/// Whether `pid`, which launchd reports as the running instance, is a
/// new instance and not the target: another pid, or the target's pid
/// with another start time (launchd's new instance got the old pid).
/// The same start time, or one that cannot be read, is not proof of a
/// new instance.
fn is_replacement<L: Launchd, P: Procs, S: Signals, C: Clock>(
    ctx: &RestartCtx<'_, L, P, S, C>,
    t: &Target,
    pid: Pid,
) -> bool {
    pid != t.pid || matches!(ctx.procs.snapshot(pid).start, Ok(start) if start != t.start)
}

/// Checks every [`SIGTERM_POLL`] whether the target has exited, for up
/// to `limit`. Returns `true` as soon as it is known to have.
fn wait_for_exit<L: Launchd, P: Procs, S: Signals, C: Clock>(
    ctx: &RestartCtx<'_, L, P, S, C>,
    t: &Target,
    limit: Duration,
) -> bool {
    let began = ctx.clock.monotonic();
    loop {
        if has_exited(ctx, t) {
            return true;
        }
        if ctx.clock.monotonic().saturating_sub(began) >= limit {
            return false;
        }
        ctx.clock.sleep_uninterruptible(SIGTERM_POLL);
    }
}

/// How much of the 50 s post-SIGTERM budget is left.
fn budget_left<L: Launchd, P: Procs, S: Signals, C: Clock>(
    ctx: &RestartCtx<'_, L, P, S, C>,
    term_at: Duration,
) -> Duration {
    let spent = ctx.clock.monotonic().saturating_sub(term_at);
    POST_SIGTERM_BUDGET.saturating_sub(spent)
}

/// Asks launchd every [`RELAUNCH_POLL`] for a new instance (see
/// [`is_replacement`]), and logs the result.
///
/// A poll is only started while at least one full `launchctl` deadline
/// of the budget remains, so even a `launchctl` call that uses its whole
/// deadline cannot carry the sequence past 50 s.
fn await_relaunch<L: Launchd, P: Procs, S: Signals, C: Clock>(
    ctx: &RestartCtx<'_, L, P, S, C>,
    t: &Target,
    term_at: Duration,
    sigkill: bool,
    log: &mut impl Write,
) -> RestartOutcome {
    let mut last_error = None;
    loop {
        let left = budget_left(ctx, term_at);
        if left.is_zero() || left < ctx.cfg.launchctl_deadline {
            break;
        }
        match ctx.launchd.job(ctx.cfg.fseventsd_label) {
            Ok(job) => {
                last_error = None;
                if let Some(new_pid) = job.pid.filter(|pid| is_replacement(ctx, t, *pid)) {
                    let after = ctx.clock.monotonic().saturating_sub(term_at);
                    let line = LogLine::new(ctx.clock.wall(), Level::Info, Event::Restarted)
                        .kv("new_pid", new_pid)
                        .kv("after_ms", after.as_millis())
                        .kv("sigkill", sigkill);
                    write_line(log, &line);
                    return RestartOutcome::Relaunched { new_pid, after };
                }
            }
            Err(error) => last_error = Some(error),
        }
        ctx.clock
            .sleep_uninterruptible(RELAUNCH_POLL.min(budget_left(ctx, term_at)));
    }

    let waited = ctx.clock.monotonic().saturating_sub(term_at);
    let mut line = LogLine::new(ctx.clock.wall(), Level::Error, Event::Error)
        .kv("what", "relaunch")
        .kv("pid", t.pid)
        .kv("waited_ms", waited.as_millis())
        .kv("sigkill", sigkill);
    if let Some(error) = last_error {
        line = line.kv("detail", bounded(&error.to_string()));
    }
    write_line(log, &line.hint(Some(RELAUNCH_HINT)));
    RestartOutcome::NotBack
}
