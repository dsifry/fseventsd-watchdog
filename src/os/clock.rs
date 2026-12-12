//! The real clock: wall time from the system clock, intervals from
//! `Instant`, and sleeps that can be cut short by the stop flag.

use crate::traits::Clock;
use crate::types::UtcMicros;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The longest stretch [`RealClock::sleep`] sleeps before it looks at
/// the stop flag again, so a stop request is noticed within this time.
const SLEEP_SLICE: Duration = Duration::from_millis(250);

/// The real clock.
///
/// Intervals come from [`Instant`], which on macOS does **not** advance
/// while the machine is asleep. That is deliberate: a cooldown or a
/// wait that spans a system sleep takes longer in wall-clock terms,
/// never shorter, which is the conservative direction for a tool that
/// restarts a system daemon.
#[derive(Debug, Clone, Copy)]
pub struct RealClock {
    /// The moment this clock was created; `monotonic` counts from here.
    origin: Instant,
}

impl RealClock {
    /// A clock whose monotonic time starts at zero now.
    pub fn new() -> RealClock {
        RealClock {
            origin: Instant::now(),
        }
    }
}

impl Default for RealClock {
    fn default() -> RealClock {
        RealClock::new()
    }
}

/// `time` as microseconds since the Unix epoch; negative for a time
/// before the epoch (a badly wrong system clock), never a panic.
pub(crate) fn micros_since_epoch(time: SystemTime) -> UtcMicros {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => UtcMicros(saturating_micros(after)),
        Err(before) => UtcMicros(-saturating_micros(before.duration())),
    }
}

/// `d` in whole microseconds, capped at `i64::MAX` (about 292,000
/// years) instead of wrapping.
fn saturating_micros(d: Duration) -> i64 {
    i64::try_from(d.as_micros()).unwrap_or(i64::MAX)
}

impl Clock for RealClock {
    fn monotonic(&self) -> Duration {
        self.origin.elapsed()
    }

    fn wall(&self) -> UtcMicros {
        micros_since_epoch(SystemTime::now())
    }

    /// Sleeps for `d` in slices of at most 250 ms, checking `stop`
    /// before each slice and once more at the end. Returns `false` as
    /// soon as it sees `stop` set, `true` after the full sleep.
    fn sleep(&self, d: Duration, stop: &AtomicBool) -> bool {
        let mut left = d;
        loop {
            if stop.load(Ordering::SeqCst) {
                return false;
            }
            if left.is_zero() {
                return true;
            }
            let slice = left.min(SLEEP_SLICE);
            thread::sleep(slice);
            left -= slice;
        }
    }

    fn sleep_uninterruptible(&self, d: Duration) {
        thread::sleep(d);
    }
}

#[cfg(test)]
#[path = "clock_tests.rs"]
mod tests;
