//! Unit tests for argument parsing and `run`.
//!
//! Tests that run the daemon or `--check` use real adapters, so each
//! asserts first that it is not running as root: as a normal user the
//! watchdog can never read fseventsd's start time, so it can never get
//! a target and can never signal anything.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::config::PRODUCTION;
use crate::os::lock::{LockOutcome, acquire_lock};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn assert_not_root() {
    // SAFETY: geteuid takes no arguments and cannot fail.
    let euid = unsafe { libc::geteuid() };
    assert_ne!(euid, 0, "these tests must never run as root");
}

fn uid() -> u32 {
    // SAFETY: getuid takes no arguments and cannot fail.
    unsafe { libc::getuid() }
}

/// A unique temp directory for one test.
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fsw-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// A `&'static str` for a path (tests leak a few bytes; `Config` needs it).
fn leak(path: PathBuf) -> &'static str {
    Box::leak(
        path.to_str()
            .expect("utf-8 path")
            .to_owned()
            .into_boxed_str(),
    )
}

/// A config with a temp lock directory and log path and the production
/// commands. The daemon creates the lock directory itself.
fn test_config(dir: &std::path::Path) -> Config {
    Config {
        lock_dir: leak(dir.join("lockdir")),
        lock_name: "lock",
        lock_owner_uid: uid(),
        log_file: leak(dir.join("watchdog.log")),
        ..PRODUCTION
    }
}

/// A writer a test can read while another thread writes to it.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Shared {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).expect("utf-8")
    }
}

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs `cli::run` once, with the stop flag as given, collecting output.
fn run_once(cfg: &Config, list: &[&str], stopped: bool) -> (i32, String, String) {
    let stop = AtomicBool::new(stopped);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(cfg, &args(list), &stop, &|| {}, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn parse_args_table() {
    assert_eq!(parse_args(&args(&[])), Ok(Mode::Daemon));
    assert_eq!(
        parse_args(&args(&["--check"])),
        Ok(Mode::Check { verbose: false })
    );
    assert_eq!(
        parse_args(&args(&["--check", "--verbose"])),
        Ok(Mode::Check { verbose: true })
    );
    assert_eq!(
        parse_args(&args(&["--verbose", "--check"])),
        Ok(Mode::Check { verbose: true })
    );
    assert_eq!(parse_args(&args(&["--version"])), Ok(Mode::Version));
    assert_eq!(parse_args(&args(&["--help"])), Ok(Mode::Help));
    for bad in [
        &["--verbose"][..],
        &["-x"],
        &["--check", "--check"],
        &["--version", "--help"],
        &["extra"],
    ] {
        let err = parse_args(&args(bad)).expect_err("must be a usage error");
        assert!(err.starts_with("usage:"), "{err}");
        assert!(err.contains("--check"), "{err}");
    }
}

#[test]
fn run_version_help_usage() {
    let cfg = test_config(&temp_dir("misc"));

    let (code, out, err) = run_once(&cfg, &["--version"], false);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            concat!("fseventsd-watchdog ", env!("CARGO_PKG_VERSION"), "\n"),
            ""
        )
    );

    let (code, out, err) = run_once(&cfg, &["--help"], false);
    assert_eq!(code, 0);
    assert!(out.starts_with("usage:"), "{out}");
    assert_eq!(err, "");

    let (code, out, err) = run_once(&cfg, &["--bogus"], false);
    assert_eq!(code, 2);
    assert_eq!(out, "");
    assert!(err.starts_with("usage:"), "{err}");
}

#[test]
fn daemon_contended_exits_1_with_hint() {
    assert_not_root();
    let cfg = test_config(&temp_dir("contended"));
    let held = acquire_lock(cfg.lock_dir, cfg.lock_name, uid());
    assert!(matches!(held, LockOutcome::Held(_)), "{held:?}");

    let (code, out, _) = run_once(&cfg, &[], false);

    assert_eq!(code, 1);
    assert!(out.contains(" ERROR error "), "{out}");
    assert!(
        out.contains("the installed watchdog is already running; use --check to inspect it"),
        "{out}"
    );
    assert!(!out.contains(" start "), "no loop may run: {out}");
}

#[test]
fn daemon_held_runs_and_stops() {
    assert_not_root();
    let cfg = test_config(&temp_dir("held"));

    let (code, out, _) = run_once(&cfg, &[], true);

    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(lines[0].contains(" INFO start "), "{out}");
    assert!(lines[1].ends_with(" INFO stop"), "{out}");
}

#[test]
fn daemon_unlocked_continues() {
    assert_not_root();
    let dir = temp_dir("unlocked");
    let cfg = test_config(&dir);
    // A lock directory that others can get into is "not ours": run
    // without the lock.
    std::fs::create_dir(cfg.lock_dir).unwrap();
    std::fs::set_permissions(
        cfg.lock_dir,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();

    let (code, out, _) = run_once(&cfg, &[], true);

    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[0].contains(" ERROR error "), "{out}");
    assert!(
        lines[0].contains("the lock directory is accessible by group or others"),
        "{out}"
    );
    assert!(
        lines[0].contains("without the single-instance lock"),
        "{out}"
    );
    assert!(lines[1].contains(" INFO start "), "{out}");
    assert!(lines[2].ends_with(" INFO stop"), "{out}");
}

#[test]
fn daemon_holds_lock_while_running() {
    assert_not_root();
    let cfg = test_config(&temp_dir("holds"));
    let stop = AtomicBool::new(false);
    let out = Shared::default();

    let code = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let mut out = out.clone();
            run(&cfg, &args(&[]), &stop, &|| {}, &mut out, &mut Vec::new())
        });

        let deadline = Instant::now() + Duration::from_secs(10);
        while !out.text().contains(" start ") {
            assert!(Instant::now() < deadline, "no start line: {}", out.text());
            std::thread::sleep(Duration::from_millis(20));
        }
        let while_running = acquire_lock(cfg.lock_dir, cfg.lock_name, uid());
        stop.store(true, Ordering::SeqCst);
        let code = handle.join().expect("run thread panicked");
        assert!(
            matches!(while_running, LockOutcome::Contended),
            "lock must be held while running: {while_running:?}"
        );
        code
    });

    assert_eq!(code, 0);
    // Another test's child can briefly inherit the descriptor between
    // its fork and exec (the flock lives as long as any copy of the
    // descriptor), so allow a moment for the release to show.
    let deadline = Instant::now() + Duration::from_secs(5);
    let after = loop {
        let outcome = acquire_lock(cfg.lock_dir, cfg.lock_name, uid());
        if matches!(outcome, LockOutcome::Held(_)) || Instant::now() >= deadline {
            break outcome;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        matches!(after, LockOutcome::Held(_)),
        "lock must be released after run: {after:?}"
    );
}

#[test]
fn check_reads_missing_log_file() {
    assert_not_root();
    let cfg = test_config(&temp_dir("nolog"));

    let (code, out, err) = run_once(&cfg, &["--check"], false);

    assert_eq!(code, 1, "{out}");
    assert_eq!(err, "");
    assert!(out.contains("watchdog log: unreadable"), "{out}");
    assert!(out.contains("PROBLEMS:"), "{out}");
}

#[test]
fn check_reads_present_log_file() {
    assert_not_root();
    let cfg = test_config(&temp_dir("withlog"));
    let now = crate::timefmt::format_rfc3339(crate::traits::Clock::wall(
        &crate::os::clock::RealClock::new(),
    ));
    std::fs::write(cfg.log_file, format!("{now} INFO status pid=1\n")).unwrap();

    let (_, out, _) = run_once(&cfg, &["--check", "--verbose"], false);

    assert!(out.contains("watchdog log: newest line"), "{out}");
    assert!(!out.contains("watchdog log: unreadable"), "{out}");
}

#[test]
fn daemon_deps_wire_the_stop_flags() {
    // Builds the adapters only; nothing is run and nothing is signalled.
    let cfg = test_config(&temp_dir("deps"));
    let stop = AtomicBool::new(false);

    let deps = daemon_deps(&cfg, &stop, RealClock::new());

    // The loop's launchctl calls are interrupted by the real stop flag.
    assert!(std::ptr::eq(deps.launchd.stop, &stop));
    // A restart under way is not: its launchctl calls get the flag
    // that nothing sets, and never the real one.
    assert!(std::ptr::eq(deps.restart_launchd.stop, &NEVER_STOP));
    assert!(!std::ptr::eq(deps.restart_launchd.stop, &stop));

    // Raising the real flag does not raise the other.
    stop.store(true, Ordering::SeqCst);
    assert!(deps.launchd.stop.load(Ordering::SeqCst));
    assert!(!deps.restart_launchd.stop.load(Ordering::SeqCst));
}

#[test]
fn nothing_ever_sets_never_stop() {
    // `NEVER_STOP` is private to cli.rs, so only code there could set
    // it. It may appear exactly twice: where it is defined and where it
    // is handed to the restart's launchd.
    let source = include_str!("cli.rs");
    let uses: Vec<&str> = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//") && line.contains("NEVER_STOP"))
        .map(str::trim)
        .collect();
    assert_eq!(
        uses,
        [
            "stop: &NEVER_STOP,",
            "static NEVER_STOP: AtomicBool = AtomicBool::new(false);"
        ]
    );
    assert!(!NEVER_STOP.load(Ordering::SeqCst));
}

// ---- The daemon-only setup (main installs the SIGTERM handler in it) -----

/// Runs `cli::run` once with the stop flag already set, and returns the
/// exit code and how many times the daemon-only setup ran.
fn setup_runs(cfg: &Config, list: &[&str]) -> (i32, usize) {
    let stop = AtomicBool::new(true);
    let runs = std::cell::Cell::new(0);
    let setup = || runs.set(runs.get() + 1);
    let code = run(
        cfg,
        &args(list),
        &stop,
        &setup,
        &mut Vec::new(),
        &mut Vec::new(),
    );
    (code, runs.get())
}

#[test]
fn one_shot_modes_never_run_the_daemon_setup() {
    assert_not_root();
    let cfg = test_config(&temp_dir("setup-one-shot"));
    // With no handler installed, SIGTERM ends these the normal way.
    for (list, expected_code) in [
        (&["--version"][..], 0),
        (&["--help"], 0),
        (&["--check"], 1),
        (&["--check", "--verbose"], 1),
        (&["--verbose", "--check"], 1),
        (&["--bogus"], 2),
        (&["--check", "extra"], 2),
    ] {
        let (code, runs) = setup_runs(&cfg, list);
        assert_eq!(code, expected_code, "{list:?}");
        assert_eq!(runs, 0, "{list:?} must not take over SIGTERM");
    }
}

#[test]
fn daemon_mode_runs_the_setup_once() {
    assert_not_root();
    let cfg = test_config(&temp_dir("setup-daemon"));
    assert_eq!(setup_runs(&cfg, &[]), (0, 1));
}

#[test]
fn daemon_setup_runs_before_the_lock_is_taken() {
    assert_not_root();
    let cfg = test_config(&temp_dir("setup-first"));
    let stop = AtomicBool::new(true);
    // The daemon creates the lock directory; it must not exist yet
    // when the setup runs.
    let seen = std::cell::Cell::new(None);
    let setup = || seen.set(Some(std::path::Path::new(cfg.lock_dir).exists()));
    let code = run(
        &cfg,
        &args(&[]),
        &stop,
        &setup,
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert_eq!(code, 0);
    assert_eq!(seen.get(), Some(false), "setup first, then the lock");
    assert!(std::path::Path::new(cfg.lock_dir).exists());
}
