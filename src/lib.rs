//! fseventsd-watchdog: restarts macOS `fseventsd` when it misbehaves.

pub mod check;
pub mod cli;
pub mod config;
pub mod logline;
pub mod os;
pub mod restart;
pub mod runner;
pub mod timefmt;
pub mod traits;
pub mod types;
pub mod watchdog;

#[cfg(test)]
mod tests;
