//! The `fseventsd-watchdog` binary: calls
//! [`fseventsd_watchdog::cli::run`], handing it the function that
//! installs the SIGTERM handler. `run` calls it in daemon mode only, so
//! `--check` and the other one-shot modes end on SIGTERM as any program
//! does. Everything else is in the library.

use std::io::{stderr, stdout};
use std::os::raw::c_int;
use std::sync::atomic::{AtomicBool, Ordering};

use fseventsd_watchdog::cli;
use fseventsd_watchdog::config::PRODUCTION;

/// Set by the SIGTERM handler; the daemon loop polls it.
static STOP: AtomicBool = AtomicBool::new(false);

/// The SIGTERM handler. It only stores to an atomic, which is
/// async-signal-safe.
extern "C" fn on_term(_signal: c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// Makes SIGTERM set [`STOP`] instead of killing the process. Called
/// by `cli::run`, in daemon mode only.
fn install_sigterm_handler() {
    // SAFETY: `sigaction` is a plain C struct for which all-zero bytes
    // are valid; we then set only the handler and an empty mask. The
    // handler is an `extern "C"` function that only does an atomic
    // store, so it is async-signal-safe, and the new action pointer is
    // valid for the call. (The function-to-integer cast goes through
    // `*const ()` because a direct `as usize` trips a lint.)
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_term as extern "C" fn(c_int) as *const () as usize;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Locked stdout is line-buffered: each log line reaches launchd's
    // log file as soon as it is written.
    let code = cli::run(
        &PRODUCTION,
        &args,
        &STOP,
        &install_sigterm_handler,
        &mut stdout().lock(),
        &mut stderr().lock(),
    );
    std::process::exit(code);
}
