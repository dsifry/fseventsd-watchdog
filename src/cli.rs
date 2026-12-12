//! The command line: argument parsing and the top-level `run`.
//!
//! `run` builds the real adapters from a [`Config`] and hands them to the
//! daemon loop or to `--check`. It takes the output streams, the stop
//! flag and the daemon-only setup as parameters so tests can drive it
//! in-process.

use std::io::Write;
use std::sync::atomic::AtomicBool;

use crate::check::{CheckDeps, check};
use crate::config::Config;
use crate::logline::{Event, Level, LogLine, write_line};
use crate::os::clock::RealClock;
use crate::os::launchd::RealLaunchd;
use crate::os::lock::{LockOutcome, acquire_lock};
use crate::os::logsearch::RealLogSearch;
use crate::os::procs::RealProcs;
use crate::os::signals::RealSignals;
use crate::traits::Clock;
use crate::types::OsError;
use crate::watchdog::{Deps, Watchdog};

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;

/// What the user asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// No arguments: run the daemon loop.
    Daemon,
    /// `--check`, optionally with `--verbose`: print a one-shot report.
    Check {
        /// Whether to print detail lines under each sub-check.
        verbose: bool,
    },
    /// `--version`.
    Version,
    /// `--help`.
    Help,
}

/// The usage text, also the body of every usage error.
const USAGE: &str = "usage: fseventsd-watchdog [--check [--verbose] | --version | --help]\n  \
(no arguments)    run the watchdog loop (the installed LaunchDaemon does this)\n  \
--check           read-only report on the watchdog and fseventsd (exit 0 all OK, 1 problems)\n  \
--check --verbose the same report with detail lines under each check\n";

/// The lock line's hint when another instance already holds the lock.
const CONTENDED_HINT: &str = "the installed watchdog is already running; use --check to inspect it";

/// What the lock line says when the lock is skipped.
const UNLOCKED_HINT: &str = "running without the single-instance lock";

/// Parses the arguments after the program name.
///
/// Returns the usage text as the error for anything unrecognised.
pub fn parse_args(args: &[String]) -> Result<Mode, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] => Ok(Mode::Daemon),
        ["--check"] => Ok(Mode::Check { verbose: false }),
        ["--check", "--verbose"] | ["--verbose", "--check"] => Ok(Mode::Check { verbose: true }),
        ["--version"] => Ok(Mode::Version),
        ["--help"] => Ok(Mode::Help),
        _ => Err(USAGE.to_owned()),
    }
}

/// Runs the program and returns its exit status.
///
/// `out` receives the daemon's log lines and the `--check` report, `err`
/// only usage errors. The daemon's `out` should be line-buffered (a
/// locked `stdout`, never a `BufWriter`) so every log line is written
/// when it is produced.
///
/// `daemon_setup` runs once, first thing, in daemon mode and in no
/// other mode. `main` passes the function that makes SIGTERM set `stop`
/// instead of ending the process. Only the daemon loop reads `stop`;
/// the one-shot modes (`--check`, `--version`, `--help`, a usage error)
/// must keep the default SIGTERM behaviour, or a `--check` waiting on
/// its log search could not be stopped with SIGTERM.
pub fn run(
    cfg: &Config,
    args: &[String],
    stop: &AtomicBool,
    daemon_setup: &dyn Fn(),
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match parse_args(args) {
        Err(usage) => {
            let _ = write!(err, "{usage}");
            2
        }
        Ok(Mode::Version) => {
            let _ = writeln!(out, "fseventsd-watchdog {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Ok(Mode::Help) => {
            let _ = write!(out, "{USAGE}");
            0
        }
        Ok(Mode::Check { verbose }) => run_check(cfg, stop, verbose, out),
        Ok(Mode::Daemon) => {
            daemon_setup();
            run_daemon(cfg, stop, out)
        }
    }
}

/// `--check`: reads the watchdog's own log and prints the report.
fn run_check(cfg: &Config, stop: &AtomicBool, verbose: bool, mut out: &mut dyn Write) -> i32 {
    let launchd = RealLaunchd { cfg, stop };
    let search = RealLogSearch {
        cfg,
        predicate: cfg.predicate,
        image: cfg.fseventsd_image,
    };
    let clock = RealClock::new();
    let deps = CheckDeps {
        launchd: &launchd,
        procs: &RealProcs,
        search: &search,
        clock: &clock,
    };
    let log_text = std::fs::read_to_string(cfg.log_file).map_err(|e| OsError::Errno {
        op: "read the watchdog log",
        errno: e.raw_os_error().unwrap_or(0),
    });
    check(cfg, &deps, log_text, verbose, &mut out)
}

/// The daemon: takes the single-instance lock, then loops until `stop`.
fn run_daemon(cfg: &Config, stop: &AtomicBool, mut out: &mut dyn Write) -> i32 {
    let clock = RealClock::new();
    // Named, and alive until this function returns: dropping the
    // descriptor releases the flock, so it must outlive the loop.
    let _lock = match acquire_lock(cfg.lock_dir, cfg.lock_name, cfg.lock_owner_uid) {
        LockOutcome::Held(fd) => Some(fd),
        LockOutcome::Contended => {
            let line = LogLine::new(clock.wall(), Level::Error, Event::Error)
                .kv("reason", "another instance holds the lock")
                .hint(Some(CONTENDED_HINT));
            write_line(&mut out, &line);
            return 1;
        }
        LockOutcome::Unlocked(reason) => {
            let line = LogLine::new(clock.wall(), Level::Error, Event::Error)
                .kv("reason", reason)
                .hint(Some(UNLOCKED_HINT));
            write_line(&mut out, &line);
            None
        }
    };

    // The same flag stops the loop and, through the watchdog, tells a
    // restart that has not yet sent SIGTERM to give up.
    Watchdog::new(cfg, daemon_deps(cfg, stop, clock), stop, out).run()
}

/// The daemon's real adapters.
type DaemonDeps<'a> =
    Deps<RealLaunchd<'a>, RealLaunchd<'a>, RealProcs, RealSignals, RealLogSearch<'a>, RealClock>;

/// Builds the daemon's adapters. `stop` is the real stop flag.
fn daemon_deps<'a>(cfg: &'a Config, stop: &'a AtomicBool, clock: RealClock) -> DaemonDeps<'a> {
    Deps {
        launchd: RealLaunchd { cfg, stop },
        // A restart that has sent SIGTERM must not be cut short by a
        // stop request, so its launchctl calls get a stop flag that is
        // never set.
        restart_launchd: RealLaunchd {
            cfg,
            stop: &NEVER_STOP,
        },
        procs: RealProcs,
        signals: RealSignals,
        search: RealLogSearch {
            cfg,
            predicate: cfg.predicate,
            image: cfg.fseventsd_image,
        },
        clock,
    }
}

/// A stop flag nothing ever sets.
static NEVER_STOP: AtomicBool = AtomicBool::new(false);
