//! Contract tests against the real macOS tools. Read-only: they never
//! change or signal anything on the system.

use fseventsd_watchdog::config::PRODUCTION;
use fseventsd_watchdog::os::launchd::RealLaunchd;
use fseventsd_watchdog::traits::Launchd;
use std::sync::atomic::AtomicBool;

#[test]
fn launchctl_fseventsd_has_pid_and_path() {
    let stop = AtomicBool::new(false);
    let launchd = RealLaunchd {
        cfg: &PRODUCTION,
        stop: &stop,
    };
    let job = launchd
        .job(PRODUCTION.fseventsd_label)
        .expect("launchctl print system/com.apple.fseventsd works without root");
    assert!(job.loaded, "fseventsd job is loaded: {job:?}");
    assert!(job.pid.is_some(), "fseventsd is running: {job:?}");
    // Task 6 adds: the pid's executable path is PRODUCTION.fseventsd_path.
}
