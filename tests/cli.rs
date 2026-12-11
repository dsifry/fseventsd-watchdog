//! Tests of the built `fseventsd-watchdog` binary.
//!
//! Each test asserts it is not running as root first: as a normal user
//! the watchdog can never read fseventsd's start time, so it can never
//! get a target and can never signal it. The daemon test only signals
//! the child process it spawned itself.

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_fseventsd-watchdog");

fn assert_not_root() {
    // SAFETY: geteuid takes no arguments and cannot fail.
    let euid = unsafe { libc::geteuid() };
    assert_ne!(euid, 0, "these tests must never run as root");
}

fn run(args: &[&str]) -> Output {
    assert_not_root();
    Command::new(BIN).args(args).output().expect("run binary")
}

#[test]
fn version_prints_crate_version() {
    let out = run(&["--version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        concat!("fseventsd-watchdog ", env!("CARGO_PKG_VERSION"), "\n")
    );
}

#[test]
fn help_exit_0() {
    let out = run(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8(out.stdout).unwrap().starts_with("usage:"));
}

#[test]
fn usage_exit_2_on_stderr() {
    let out = run(&["--nonsense"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8(out.stderr).unwrap().starts_with("usage:"));
}

#[test]
fn check_as_user_exits_1_with_footprint_fail() {
    let out = run(&["--check"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("footprint:"), "{text}");
    assert!(text.contains("run with sudo"), "{text}");
}

#[test]
fn daemon_starts_and_stops_on_sigterm() {
    assert_not_root();
    let mut child = Command::new(BIN)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("spawn daemon");
    let pid = i32::try_from(child.id()).expect("pid fits i32");
    assert!(pid > 1);

    // Reads stdout on a thread so the test can time out.
    let stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    // Kills only the process group this test created.
    let fail = |child: &mut std::process::Child, why: &str| -> ! {
        // SAFETY: `pid` is the group of the child this test spawned.
        unsafe { libc::killpg(pid, libc::SIGKILL) };
        let _ = child.wait();
        panic!("{why}");
    };

    let mut lines = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                let started = line.contains(" start ");
                lines.push(line);
                if started {
                    break;
                }
            }
            Err(_) => fail(&mut child, &format!("no start line: {lines:?}")),
        }
    }

    // SAFETY: `pid` is the child this test spawned.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    let deadline = Instant::now() + Duration::from_secs(2);
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        if Instant::now() >= deadline {
            fail(&mut child, "daemon did not exit within 2 s of SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.code(), Some(0));
    lines.extend(rx.iter());
    assert!(
        lines.iter().any(|l| l.contains(" stop")),
        "no stop line: {lines:?}"
    );
}
