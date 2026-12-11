use super::*;
use std::sync::Arc;
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[test]
fn new_starts_counting_from_now() {
    let clock = RealClock::new();
    assert!(clock.monotonic() < Duration::from_secs(1));
}

#[test]
fn default_is_the_same_as_new() {
    let clock = RealClock::default();
    assert!(clock.monotonic() < Duration::from_secs(1));
}

#[test]
fn monotonic_advances_and_never_goes_backwards() {
    let clock = RealClock::new();
    let first = clock.monotonic();
    thread::sleep(Duration::from_millis(20));
    let second = clock.monotonic();
    assert!(second >= first + Duration::from_millis(20));
    assert!(clock.monotonic() >= second);
}

#[test]
fn wall_matches_the_system_clock() {
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros() as i64;
    let wall = RealClock::new().wall();
    let after = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros() as i64;
    assert!(
        before <= wall.0 && wall.0 <= after,
        "{before} {wall:?} {after}"
    );
}

#[test]
fn micros_since_epoch_at_the_epoch_is_zero() {
    assert_eq!(micros_since_epoch(UNIX_EPOCH), UtcMicros(0));
}

#[test]
fn micros_since_epoch_counts_microseconds() {
    let t = UNIX_EPOCH + Duration::from_micros(1_500_001);
    assert_eq!(micros_since_epoch(t), UtcMicros(1_500_001));
}

#[test]
fn micros_since_epoch_before_the_epoch_is_negative() {
    let t = UNIX_EPOCH - Duration::from_micros(2_000_003);
    assert_eq!(micros_since_epoch(t), UtcMicros(-2_000_003));
}

#[test]
fn full_sleep_returns_true_after_the_whole_duration() {
    // 300 ms is longer than one slice, so the loop runs more than once.
    let clock = RealClock::new();
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    assert!(clock.sleep(Duration::from_millis(300), &stop));
    assert!(started.elapsed() >= Duration::from_millis(300));
}

#[test]
fn zero_sleep_returns_true() {
    let stop = AtomicBool::new(false);
    assert!(RealClock::new().sleep(Duration::ZERO, &stop));
}

#[test]
fn sleep_returns_early_on_stop() {
    let clock = RealClock::new();
    let stop = Arc::new(AtomicBool::new(false));
    let setter = {
        let stop = Arc::clone(&stop);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            stop.store(true, Ordering::SeqCst);
        })
    };
    let started = Instant::now();
    assert!(!clock.sleep(Duration::from_secs(5), &stop));
    assert!(started.elapsed() < Duration::from_secs(1));
    setter.join().unwrap();
}

#[test]
fn sleep_with_stop_already_set_returns_false_at_once() {
    let stop = AtomicBool::new(true);
    let started = Instant::now();
    assert!(!RealClock::new().sleep(Duration::from_secs(5), &stop));
    assert!(started.elapsed() < Duration::from_millis(200));
}

#[test]
fn stop_during_the_last_slice_still_returns_false() {
    let clock = RealClock::new();
    let stop = Arc::new(AtomicBool::new(false));
    let setter = {
        let stop = Arc::clone(&stop);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            stop.store(true, Ordering::SeqCst);
        })
    };
    assert!(!clock.sleep(Duration::from_millis(200), &stop));
    setter.join().unwrap();
}

#[test]
fn sleep_uninterruptible_ignores_stop() {
    // The method takes no stop flag at all; a set flag elsewhere in the
    // process cannot shorten it.
    let stop = AtomicBool::new(true);
    let started = Instant::now();
    RealClock::new().sleep_uninterruptible(Duration::from_millis(120));
    assert!(started.elapsed() >= Duration::from_millis(120));
    assert!(stop.load(Ordering::SeqCst));
}
