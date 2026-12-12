//! Runs one external command safely: no shell, a cleared environment,
//! capped output, a deadline and the stop flag.
//!
//! Every child gets its own process group, so on a timeout the whole
//! group (the child and anything it started) is killed, then the child is
//! reaped. stdout and stderr are read on two threads while the main
//! thread waits, so a child that fills one pipe cannot stall the other.
//! If one of those threads cannot be started, the child is killed and
//! reaped and the call fails with an error instead of a panic.

use crate::os::killpg_raw;
use crate::types::{OsError, Pid};
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{Scope, ScopedJoinHandle};
use std::time::{Duration, Instant};

/// How often the runner checks whether the child has exited.
const POLL: Duration = Duration::from_millis(10);

/// The only environment variable a child gets.
const CHILD_PATH: &str = "/usr/bin:/bin";

/// Number of output pipes read (stdout and stderr).
const READERS: usize = 2;

/// What a finished child produced.
#[derive(Debug, Clone, PartialEq)]
pub struct ChildOutput {
    /// Exit code, or -1 if the child was killed by a signal.
    pub status: i32,
    /// stdout, with invalid UTF-8 replaced.
    pub stdout: String,
    /// stderr, with invalid UTF-8 replaced.
    pub stderr: String,
    /// Wall time from spawn to exit.
    pub elapsed: Duration,
}

/// What one reader thread returns: the bytes kept, and whether the
/// pipe held more than the cap.
type Captured = (Vec<u8>, bool);

/// A running reader thread.
type Reader<'scope> = ScopedJoinHandle<'scope, Captured>;

/// What starting a reader thread is called in an error.
const START_READER: &str = "start an output reader thread";

/// The work of one reader thread: read `pipe` to its end, keeping at
/// most `cap` bytes.
pub(crate) struct ReaderJob<'env> {
    pipe: Box<dyn Read + Send>,
    cap: usize,
    shared: Shared<'env>,
}

/// Starts the reader threads. A trait so that a test can make a start
/// fail; [`OsThreads`] is the real one.
pub(crate) trait Threads {
    /// Starts a thread in `scope` that does `job`. The OS can refuse
    /// (it has a limit on threads); that is the error.
    fn spawn_reader<'scope, 'env>(
        &self,
        scope: &'scope Scope<'scope, 'env>,
        job: ReaderJob<'env>,
    ) -> io::Result<Reader<'scope>>;
}

/// Real threads, from the operating system.
pub(crate) struct OsThreads;

impl Threads for OsThreads {
    fn spawn_reader<'scope, 'env>(
        &self,
        scope: &'scope Scope<'scope, 'env>,
        mut job: ReaderJob<'env>,
    ) -> io::Result<Reader<'scope>> {
        // Unlike `Scope::spawn`, this returns the error instead of
        // panicking when the thread cannot be created.
        std::thread::Builder::new().spawn_scoped(scope, move || {
            read_capped(&mut job.pipe, job.cap, job.shared)
        })
    }
}

/// The error for a reader thread that could not be started.
fn reader_start_error(error: &io::Error) -> OsError {
    OsError::Errno {
        op: START_READER,
        errno: error.raw_os_error().unwrap_or(0),
    }
}

/// Kills the child's process group and reaps the child, after a reader
/// thread could not be started. Returns the error to report.
///
/// This must happen before any reader that did start is joined (which
/// leaving the thread scope does too): a reader only finishes when its
/// pipe closes, and the child holds the pipe open while it runs.
fn give_up(child: &mut Child, error: &io::Error) -> OsError {
    kill_group(child);
    child.wait().expect("wait on our own unreaped child");
    reader_start_error(error)
}

/// Runs `cmd` (an absolute path) with `args` and waits for it.
///
/// - Spawn failure → `Spawn`.
/// - A thread to read the output cannot be started → `Errno` (the
///   child's process group is killed and the child reaped first).
/// - More than `cap` bytes on stdout or stderr → `OutputCapped` (the
///   child's process group is killed).
/// - `deadline` passes, or `stop` is `Some` and becomes set → `Timeout`
///   (the group is killed). Callers tell a stop from a real timeout by
///   checking the flag themselves. `stop: None` ignores the flag.
///   The deadline also covers a process that inherited an output pipe
///   and keeps it open after the child exits.
/// - A non-zero exit status is **not** an error; callers decide.
pub fn run(
    cmd: &'static str,
    args: &[&str],
    deadline: Duration,
    cap: usize,
    stop: Option<&AtomicBool>,
) -> Result<ChildOutput, OsError> {
    run_with(cmd, args, deadline, cap, stop, &OsThreads)
}

/// [`run`], with the reader threads started through `threads`.
pub(crate) fn run_with(
    cmd: &'static str,
    args: &[&str],
    deadline: Duration,
    cap: usize,
    stop: Option<&AtomicBool>,
    threads: &dyn Threads,
) -> Result<ChildOutput, OsError> {
    let started = Instant::now();
    let mut child = Command::new(cmd)
        .args(args)
        .env_clear()
        .env("PATH", CHILD_PATH)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| OsError::Spawn {
            cmd,
            errno: e.raw_os_error().unwrap_or(0),
        })?;
    let out_pipe = child.stdout.take().expect("stdout was set to piped");
    let err_pipe = child.stderr.take().expect("stderr was set to piped");
    let over_cap = AtomicBool::new(false);
    let readers_done = AtomicUsize::new(0);
    let shared = Shared {
        over_cap: &over_cap,
        readers_done: &readers_done,
    };
    let job = |pipe: Box<dyn Read + Send>| ReaderJob { pipe, cap, shared };

    let (status, killed, out, err) = std::thread::scope(|s| {
        let out_reader = match threads.spawn_reader(s, job(Box::new(out_pipe))) {
            Ok(reader) => reader,
            Err(error) => return Err(give_up(&mut child, &error)),
        };
        let err_reader = match threads.spawn_reader(s, job(Box::new(err_pipe))) {
            Ok(reader) => reader,
            Err(error) => {
                // Kill first: the stdout reader ends only when the
                // child's end of the pipe is closed.
                let error = give_up(&mut child, &error);
                out_reader.join().expect("stdout reader does not panic");
                return Err(error);
            }
        };
        let (status, killed) = wait(&mut child, started, deadline, stop, shared);
        let out = out_reader.join().expect("stdout reader does not panic");
        let err = err_reader.join().expect("stderr reader does not panic");
        Ok((status, killed, out, err))
    })?;

    if out.1 || err.1 {
        return Err(OsError::OutputCapped { cmd });
    }
    if killed {
        return Err(OsError::Timeout { cmd });
    }
    Ok(ChildOutput {
        status,
        stdout: String::from_utf8_lossy(&out.0).into_owned(),
        stderr: String::from_utf8_lossy(&err.0).into_owned(),
        elapsed: started.elapsed(),
    })
}

/// State the reader threads share with the waiting thread.
#[derive(Clone, Copy)]
struct Shared<'a> {
    /// Raised by a reader that saw more than `cap` bytes.
    over_cap: &'a AtomicBool,
    /// How many readers have reached the end of their pipe (0..=2).
    readers_done: &'a AtomicUsize,
}

/// Waits for `child`, killing its process group if the output cap is hit,
/// the deadline passes or the stop flag is raised.
///
/// The child is reaped only after both pipes have closed. Until then a
/// process that inherited a pipe (say a background grandchild) may still
/// hold it open, and the deadline must still be able to kill the group.
/// Killing is safe only while the child is unreaped: until then its pid,
/// which is the group id, cannot be reused by an unrelated process.
///
/// Returns the exit status (-1 for a signal) and whether we killed it.
fn wait(
    child: &mut Child,
    started: Instant,
    deadline: Duration,
    stop: Option<&AtomicBool>,
    shared: Shared<'_>,
) -> (i32, bool) {
    loop {
        if shared.readers_done.load(Ordering::SeqCst) == READERS
            && let Some(status) = child
                .try_wait()
                .expect("try_wait on our own unreaped child")
        {
            return (status.code().unwrap_or(-1), false);
        }
        if shared.over_cap.load(Ordering::SeqCst)
            || started.elapsed() >= deadline
            || stop.is_some_and(|f| f.load(Ordering::SeqCst))
        {
            kill_group(child);
            let status = child.wait().expect("wait on our own unreaped child");
            return (status.code().unwrap_or(-1), true);
        }
        std::thread::sleep(POLL);
    }
}

/// Sends SIGKILL to the child's process group. Call only while the child
/// is unreaped.
fn kill_group(child: &Child) {
    // The child leads its own group (`process_group(0)`), so its pid is
    // the group id. `Pid::new` enforces pgid > 1: killpg(0) would hit our
    // own group and killpg(1) init's.
    let pgid = Pid::new(i64::from(child.id())).expect("a spawned child's pid is > 1");
    // `Pid` guarantees the value fits in an i32, so this cast is exact.
    // The result is ignored: the only possible failure is ESRCH (no live
    // member left), and we reap the child next either way.
    let _ = killpg_raw(pgid.get() as i32, libc::SIGKILL);
}

/// Reads `pipe` to EOF, keeping at most `cap` bytes.
///
/// Reads one byte past `cap` to detect overflow, then stops reading and
/// raises `over_cap` so the waiting thread kills the child. Read errors
/// end the read early (the bytes so far are kept). Counts itself in
/// `readers_done` when finished.
fn read_capped(pipe: &mut dyn Read, cap: usize, shared: Shared<'_>) -> Captured {
    let mut buf = Vec::new();
    let _ = pipe.take(cap as u64 + 1).read_to_end(&mut buf);
    let capped = buf.len() > cap;
    shared.over_cap.fetch_or(capped, Ordering::SeqCst);
    shared.readers_done.fetch_add(1, Ordering::SeqCst);
    buf.truncate(cap);
    (buf, capped)
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod tests;
