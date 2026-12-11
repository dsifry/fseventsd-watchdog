use super::*;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command};

/// A `/bin/sleep 30` child this test spawned; killed and reaped on drop
/// so a failing assertion never leaves it behind.
struct Sleeper(Child);

impl Sleeper {
    fn spawn() -> Sleeper {
        Sleeper(Command::new("/bin/sleep").arg("30").spawn().unwrap())
    }

    fn pid(&self) -> Pid {
        Pid::new(i64::from(self.0.id())).unwrap()
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn map_kill_success() {
    assert_eq!(map_kill(0, 0), Ok(()));
}

#[test]
fn map_kill_success_ignores_stale_errno() {
    assert_eq!(map_kill(0, libc::EPERM), Ok(()));
}

#[test]
fn map_kill_esrch() {
    assert_eq!(
        map_kill(-1, libc::ESRCH),
        Err(OsError::Errno {
            op: "kill",
            errno: libc::ESRCH
        })
    );
}

#[test]
fn map_kill_eperm() {
    assert_eq!(
        map_kill(-1, libc::EPERM),
        Err(OsError::Errno {
            op: "kill",
            errno: libc::EPERM
        })
    );
}

#[test]
fn map_kill_unexpected_positive_rc_is_an_error() {
    assert_eq!(
        map_kill(1, 0),
        Err(OsError::Errno {
            op: "kill",
            errno: 0
        })
    );
}

#[test]
fn signal_number_term_is_sigterm() {
    assert_eq!(signal_number(Sig::Term), libc::SIGTERM);
    assert_eq!(signal_number(Sig::Term), 15);
}

#[test]
fn signal_number_kill_is_sigkill() {
    assert_eq!(signal_number(Sig::Kill), libc::SIGKILL);
    assert_eq!(signal_number(Sig::Kill), 9);
}

#[test]
fn raw_pid_is_the_same_positive_number() {
    assert_eq!(raw_pid(Pid::new(2).unwrap()), 2);
    assert_eq!(raw_pid(Pid::new(32084).unwrap()), 32084);
    assert_eq!(raw_pid(Pid::new(i64::from(i32::MAX)).unwrap()), i32::MAX);
}

#[test]
fn kill_raw_signal_zero_reaches_own_child() {
    let child = Sleeper::spawn();
    let (rc, _errno) = kill_raw(raw_pid(child.pid()), 0);
    assert_eq!(rc, 0);
}

#[test]
fn kill_signal_sent() {
    let mut child = Sleeper::spawn();
    assert_eq!(RealSignals.send(child.pid(), Sig::Kill), Ok(()));
    let status = child.0.wait().unwrap();
    assert_eq!(
        status.signal(),
        Some(9),
        "child died of SIGKILL: {status:?}"
    );
}

#[test]
fn term_signal_sent() {
    let mut child = Sleeper::spawn();
    assert_eq!(RealSignals.send(child.pid(), Sig::Term), Ok(()));
    let status = child.0.wait().unwrap();
    assert_eq!(
        status.signal(),
        Some(15),
        "child died of SIGTERM: {status:?}"
    );
}
