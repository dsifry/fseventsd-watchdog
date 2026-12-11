use super::*;

const F1: &str = "/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/FSEvents.framework/Versions/A/Support/fseventsd";

#[test]
fn production_values() {
    let c = PRODUCTION;
    assert_eq!(c.launchctl, "/bin/launchctl");
    assert_eq!(c.log, "/usr/bin/log");
    assert_eq!(c.fseventsd_label, "com.apple.fseventsd");
    assert_eq!(c.fseventsd_path, F1);
    assert_eq!(c.own_label, "local.fseventsd-watchdog");
    assert_eq!(c.log_file, "/var/log/fseventsd-watchdog.log");
    assert_eq!(c.lock_path, "/var/run/fseventsd-watchdog.lock");
    assert_eq!(c.lock_owner_uid, 0);
    assert_eq!(c.fseventsd_image, "fseventsd");
    assert_eq!(
        c.predicate,
        format!(
            "processImagePath == \"{F1}\" AND eventMessage BEGINSWITH \"event table has grown too large\""
        )
    );
    assert!(c.predicate.contains(F1));
    assert_eq!(c.launchctl_deadline, Duration::from_secs(10));
    assert_eq!(c.log_deadline, Duration::from_secs(60));
    assert_eq!(c.startup_deadline, Duration::from_secs(120));
    assert_eq!(c.output_cap, 1 << 20);
}

#[test]
fn timing_constants() {
    assert_eq!(TICK, Duration::from_secs(60));
    assert_eq!(WARNING_POLL_EVERY_TICKS, 2);
    assert_eq!(THRESHOLD_BYTES, 1 << 30);
    assert_eq!(THRESHOLD_READINGS, 2);
    assert_eq!(COOLDOWN, Duration::from_secs(900));
    assert_eq!(RESTART_WARN_COUNT, 4);
    assert_eq!(RESTART_WARN_WINDOW, Duration::from_secs(7200));
    assert_eq!(MIN_AGE, Duration::from_secs(60));
    assert_eq!(WINDOW_OVERLAP, Duration::from_secs(60));
    assert_eq!(MIN_WINDOW, Duration::from_secs(300));
    assert_eq!(STARTUP_SEARCH_RETRY, Duration::from_secs(600));
    assert_eq!(SIGTERM_WAIT, Duration::from_secs(10));
    assert_eq!(SIGTERM_POLL, Duration::from_millis(250));
    assert_eq!(SIGKILL_WAIT, Duration::from_secs(5));
    assert_eq!(RELAUNCH_POLL, Duration::from_secs(1));
    assert_eq!(RELAUNCH_WAIT, Duration::from_secs(30));
    assert_eq!(POST_SIGTERM_BUDGET, Duration::from_secs(50));
    assert_eq!(STATUS_INTERVAL, Duration::from_secs(3600));
    assert_eq!(CHECK_LOG_STALE, Duration::from_secs(7200));
    assert_eq!(CHECK_WARNING_WINDOW, "10m");
}
