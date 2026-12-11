use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

/// A fresh, empty directory unique to this test process and call.
fn unique_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("fswd-runner-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes an executable `#!/bin/sh` script into `dir` and returns its
/// path as the `&'static str` that `run` wants (leaked: tests only).
fn script_in(dir: &Path, body: &str) -> &'static str {
    let path = dir.join("fake");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    Box::leak(path.to_str().unwrap().to_owned().into_boxed_str())
}

/// A fake executable in its own new directory.
fn script(body: &str) -> &'static str {
    script_in(&unique_dir(), body)
}

const LONG: Duration = Duration::from_secs(10);
const CAP: usize = 1 << 20;

/// `ps -o stat=` for `pid`: empty if the process no longer exists.
fn ps_stat(pid: &str) -> String {
    let out = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn normal_output() {
    let cmd = script("echo out; echo err >&2");
    let out = run(cmd, &[], LONG, CAP, None).unwrap();
    assert_eq!(out.status, 0);
    assert_eq!(out.stdout, "out\n");
    assert_eq!(out.stderr, "err\n");
    assert!(out.elapsed < LONG);
}

#[test]
fn args_are_passed_as_argv_not_through_a_shell() {
    let cmd = script(r#"printf '%s\n' "$@""#);
    let out = run(cmd, &["a b", "$HOME", "x;y"], LONG, CAP, None).unwrap();
    assert_eq!(out.stdout, "a b\n$HOME\nx;y\n");
}

#[test]
fn nonzero_exit_is_ok_with_status() {
    let cmd = script("echo partial; exit 3");
    let out = run(cmd, &[], LONG, CAP, None).unwrap();
    assert_eq!(out.status, 3);
    assert_eq!(out.stdout, "partial\n");
}

#[test]
fn killed_by_signal_reports_minus_one() {
    // The script kills only itself.
    let cmd = script("kill -9 $$");
    let out = run(cmd, &[], LONG, CAP, None).unwrap();
    assert_eq!(out.status, -1);
}

#[test]
fn invalid_utf8_is_replaced() {
    let cmd = script(r"printf 'a\377b'");
    let out = run(cmd, &[], LONG, CAP, None).unwrap();
    assert_eq!(out.stdout, "a\u{fffd}b");
}

#[test]
fn stdin_is_empty() {
    // `cat` would block forever if stdin were inherited from a terminal.
    let cmd = script("cat; echo done");
    let out = run(cmd, &[], LONG, CAP, None).unwrap();
    assert_eq!(out.stdout, "done\n");
}

#[test]
fn env_is_cleared() {
    let cmd = script(r#"printf '%s|%s|%s|%s' "$PATH" "$HOME" "$USER" "$LLVM_PROFILE_FILE""#);
    let out = run(cmd, &[], LONG, CAP, None).unwrap();
    assert_eq!(out.stdout, "/usr/bin:/bin|||");
}

#[test]
fn child_leads_its_own_process_group() {
    let cmd = script("echo $$; ps -o pgid= -p $$");
    let out = run(cmd, &[], LONG, CAP, None).unwrap();
    let mut lines = out.stdout.lines().map(str::trim);
    let pid = lines.next().unwrap().to_owned();
    let pgid = lines.next().unwrap().to_owned();
    assert_eq!(pid, pgid);
    assert_ne!(pgid, ps_stat_pgid_of_self());
}

/// This test process's own process group id.
fn ps_stat_pgid_of_self() -> String {
    let out = Command::new("/bin/ps")
        .args(["-o", "pgid=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn deadline_kills_and_reaps_group() {
    let dir = unique_dir();
    let pids = dir.join("pids");
    // Runs the signed `/bin/sh` with `-c` rather than a freshly written
    // script: macOS scans a new executable on its first exec (measured
    // 150-230 ms here), which would eat most of a 200 ms deadline.
    let body = format!(
        "sleep 30 &\necho \"$$ $!\" > '{}'\nsleep 30",
        pids.display()
    );
    let cmd = "/bin/sh";
    let started = Instant::now();
    let err = run(cmd, &["-c", &body], Duration::from_millis(200), CAP, None).unwrap_err();
    assert_eq!(err, OsError::Timeout { cmd });
    assert!(started.elapsed() < Duration::from_secs(2));

    let text = fs::read_to_string(&pids).expect("script wrote its pids before the deadline");
    let mut it = text.split_whitespace();
    let shell = it.next().unwrap().to_owned();
    let background = it.next().unwrap().to_owned();
    // The direct child was waited for by `run`, so it is fully gone.
    assert_eq!(ps_stat(&shell), "", "direct child must be reaped");
    // The background sleep was in the same group, so it was killed too.
    // It was reparented to launchd, which reaps it shortly; until then
    // it may show as a zombie.
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        let stat = ps_stat(&background);
        if stat.is_empty() || stat.starts_with('Z') {
            break;
        }
        assert!(
            Instant::now() < until,
            "background sleep {background} still alive: {stat}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn output_over_cap_is_error() {
    let cmd = script("yes | head -c 2000000");
    let started = Instant::now();
    let err = run(cmd, &[], LONG, CAP, None).unwrap_err();
    assert_eq!(err, OsError::OutputCapped { cmd });
    // The child could not finish on its own (the pipe was full), so
    // returning well before the deadline proves it was killed.
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn stderr_over_cap_is_error() {
    let cmd = script("yes | head -c 2000000 >&2");
    let err = run(cmd, &[], LONG, CAP, None).unwrap_err();
    assert_eq!(err, OsError::OutputCapped { cmd });
}

#[test]
fn small_overflow_after_exit_is_capped() {
    let cmd = script("printf 0123456789A");
    let err = run(cmd, &[], LONG, 10, None).unwrap_err();
    assert_eq!(err, OsError::OutputCapped { cmd });
}

#[test]
fn output_exactly_at_cap_is_ok() {
    let cmd = script("printf 0123456789");
    let out = run(cmd, &[], LONG, 10, None).unwrap();
    assert_eq!(out.stdout, "0123456789");
}

#[test]
fn missing_executable_is_spawn_error() {
    let cmd = "/nonexistent/fswd-no-such-command";
    let err = run(cmd, &[], LONG, CAP, None).unwrap_err();
    assert_eq!(
        err,
        OsError::Spawn {
            cmd,
            errno: libc::ENOENT
        }
    );
}

#[test]
fn stop_flag_interrupts_wait() {
    let cmd = script("sleep 30");
    let stop = AtomicBool::new(true);
    let started = Instant::now();
    let err = run(cmd, &[], LONG, CAP, Some(&stop)).unwrap_err();
    assert_eq!(err, OsError::Timeout { cmd });
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn stop_flag_clear_lets_child_finish() {
    let cmd = script("sleep 0.1; echo ok");
    let stop = AtomicBool::new(false);
    let out = run(cmd, &[], LONG, CAP, Some(&stop)).unwrap();
    assert_eq!(out.stdout, "ok\n");
}

#[test]
fn stop_none_ignores_flag() {
    // A raised stop flag exists, but the caller passes `None`, as the
    // restart sequence does, so the child runs to completion.
    let raised = AtomicBool::new(true);
    assert!(raised.load(Ordering::SeqCst));
    let cmd = script("sleep 0.3; echo finished");
    let out = run(cmd, &[], LONG, CAP, None).unwrap();
    assert_eq!(out.stdout, "finished\n");
    assert!(out.elapsed >= Duration::from_millis(300));
}

#[test]
fn grandchild_holding_pipe_is_killed_at_deadline() {
    // The direct child exits at once, but its background `sleep` keeps
    // stdout open. The deadline must still hold, and the group must be
    // killed while the child is unreaped (so its pgid cannot be reused).
    let dir = unique_dir();
    let pid_file = dir.join("bg");
    let body = format!("sleep 30 &\necho $! > '{}'\nexit 0", pid_file.display());
    let cmd = "/bin/sh";
    let started = Instant::now();
    let err = run(cmd, &["-c", &body], Duration::from_millis(300), CAP, None).unwrap_err();
    assert_eq!(err, OsError::Timeout { cmd });
    assert!(started.elapsed() < Duration::from_secs(2));
    let background = fs::read_to_string(&pid_file).unwrap().trim().to_owned();
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        let stat = ps_stat(&background);
        if stat.is_empty() || stat.starts_with('Z') {
            break;
        }
        assert!(
            Instant::now() < until,
            "background sleep still alive: {stat}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn child_that_closes_its_pipes_still_meets_deadline() {
    let cmd = "/bin/sh";
    let started = Instant::now();
    let err = run(
        cmd,
        &["-c", "exec >&- 2>&-; sleep 30"],
        Duration::from_millis(300),
        CAP,
        None,
    )
    .unwrap_err();
    assert_eq!(err, OsError::Timeout { cmd });
    assert!(started.elapsed() < Duration::from_secs(2));
}
