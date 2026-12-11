//! Fixed configuration: paths, labels, deadlines and timing constants.
//!
//! Everything is a compile-time constant so the daemon has no config file
//! to get wrong. Tests build their own `Config` values to point at fakes.

use std::time::Duration;

/// The fseventsd binary path, as a macro because `concat!` only accepts
/// literals, not `const` items.
macro_rules! f1_path {
    () => {
        "/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/FSEvents.framework/Versions/A/Support/fseventsd"
    };
}

/// Where the watchdog finds the outside world.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// Absolute path of `launchctl`.
    pub launchctl: &'static str,
    /// Absolute path of the `log` tool.
    pub log: &'static str,
    /// launchd label of fseventsd.
    pub fseventsd_label: &'static str,
    /// Full path of the fseventsd executable.
    pub fseventsd_path: &'static str,
    /// launchd label of this watchdog.
    pub own_label: &'static str,
    /// The watchdog's own log file.
    pub log_file: &'static str,
    /// The directory that holds the single-instance lock file. Only
    /// its owner may get into it; the daemon creates it at start.
    pub lock_dir: &'static str,
    /// The lock file's name inside `lock_dir` (a plain name, no `/`).
    pub lock_name: &'static str,
    /// The uid that must own the lock directory and the lock file.
    pub lock_owner_uid: u32,
    /// The image basename that log records must carry.
    pub fseventsd_image: &'static str,
    /// The `log show` predicate for the overflow warning.
    pub predicate: &'static str,
    /// Deadline for one `launchctl` call.
    pub launchctl_deadline: Duration,
    /// Deadline for one regular `log show` call.
    pub log_deadline: Duration,
    /// Deadline for the one-off search at startup.
    pub startup_deadline: Duration,
    /// Maximum bytes captured from each child output stream.
    pub output_cap: usize,
}

/// The real configuration used by the installed daemon.
pub const PRODUCTION: Config = Config {
    launchctl: "/bin/launchctl",
    log: "/usr/bin/log",
    fseventsd_label: "com.apple.fseventsd",
    fseventsd_path: f1_path!(),
    own_label: "local.fseventsd-watchdog",
    log_file: "/var/log/fseventsd-watchdog.log",
    lock_dir: "/var/run/fseventsd-watchdog",
    lock_name: "lock",
    lock_owner_uid: 0,
    fseventsd_image: "fseventsd",
    predicate: concat!(
        "processImagePath == \"",
        f1_path!(),
        "\" AND eventMessage BEGINSWITH \"event table has grown too large\""
    ),
    launchctl_deadline: Duration::from_secs(10),
    log_deadline: Duration::from_secs(60),
    startup_deadline: Duration::from_secs(120),
    output_cap: 1 << 20,
};

/// Time between watchdog ticks.
pub const TICK: Duration = Duration::from_secs(60);
/// The log is searched for the warning on every Nth tick.
pub const WARNING_POLL_EVERY_TICKS: u32 = 2;
/// Physical footprint above which fseventsd counts as bloated (1 GiB).
pub const THRESHOLD_BYTES: u64 = 1 << 30;
/// Consecutive over-threshold readings needed before restarting.
pub const THRESHOLD_READINGS: u32 = 2;
/// Minimum time between restarts, measured from the SIGTERM.
pub const COOLDOWN: Duration = Duration::from_secs(900);
/// Log a WARN when more than this many restarts happen within the window.
pub const RESTART_WARN_COUNT: usize = 4;
/// The window for `RESTART_WARN_COUNT`.
pub const RESTART_WARN_WINDOW: Duration = Duration::from_secs(7200);
/// fseventsd must be at least this old before it is restarted.
pub const MIN_AGE: Duration = Duration::from_secs(60);
/// How far a log search window overlaps the previous one.
pub const WINDOW_OVERLAP: Duration = Duration::from_secs(60);
/// Shortest log search window.
pub const MIN_WINDOW: Duration = Duration::from_secs(300);
/// Minimum gap before retrying a timed-out startup search.
pub const STARTUP_SEARCH_RETRY: Duration = Duration::from_secs(600);
/// How long to wait for fseventsd to exit after SIGTERM.
pub const SIGTERM_WAIT: Duration = Duration::from_secs(10);
/// How often to check for exit while waiting.
pub const SIGTERM_POLL: Duration = Duration::from_millis(250);
/// How long to wait for fseventsd to exit after SIGKILL.
pub const SIGKILL_WAIT: Duration = Duration::from_secs(5);
/// How often to check whether launchd relaunched fseventsd.
pub const RELAUNCH_POLL: Duration = Duration::from_secs(1);
/// Upper bound on the whole post-SIGTERM part of a restart.
pub const POST_SIGTERM_BUDGET: Duration = Duration::from_secs(50);
/// How often to write a status line.
pub const STATUS_INTERVAL: Duration = Duration::from_secs(3600);
/// `--check` fails if the watchdog log has been silent this long.
pub const CHECK_LOG_STALE: Duration = Duration::from_secs(7200);
/// The `log show --last` value `--check` uses for recent warnings.
pub const CHECK_WARNING_WINDOW: &str = "10m";

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
