//! fseventsd-watchdog: restarts macOS `fseventsd` when it misbehaves.

pub mod config;
pub mod logline;
pub mod os;
pub mod runner;
pub mod timefmt;
pub mod traits;
pub mod types;
