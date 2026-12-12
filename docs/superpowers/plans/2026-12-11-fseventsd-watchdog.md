# fseventsd-watchdog Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. In this repo the execution method is chosen by the user from metaswarm's 3-option menu (CLAUDE.md).

**Goal:** A Rust root LaunchDaemon that restarts macOS `fseventsd` when it logs `event table has grown too large` or its physical footprint stays above 1 GiB, safely and observably.

**Architecture:** A library crate (`src/lib.rs`) holds all logic. Decision logic (`watchdog`, `restart`, `check`) depends on five traits (`Launchd`, `Procs`, `Signals`, `LogSearch`, `Clock`) and is tested with fakes. Each OS adapter is a branch-free `unsafe` shim plus a pure `map_*` function. `src/main.rs` is a thin shim over `cli::run`, covered by built-binary tests.

**Tech Stack:** Rust stable (1.100), edition 2024, `libc` 0.2.191 (only dependency), `cargo llvm-cov`, GitHub Actions `macos-latest`.

**Spec:** `docs/superpowers/specs/2026-12-09-fseventsd-watchdog-design.md` (approved 2026-12-11). GitHub issue #1, BEADS epic `fseventsd-watchdog-oxk`. Executors read the spec; section names below (e.g. "Safety rails") refer to it.

## Global Constraints

- Edition 2024; `[dependencies] libc = "0.2.191"` and nothing else. Dev-dependencies: none needed (temp dirs via `std::env::temp_dir()` + pid-unique names).
- `unsafe` only in `src/os/*.rs` shims and `src/main.rs`'s signal handler install, each block with `// SAFETY:`.
- 100% lines, functions, regions of **production code**: `cargo llvm-cov --fail-under-lines 100 --fail-under-functions 100 --fail-under-regions 100`. No `#[coverage(off)]`, no `--ignore-filename-regex`. Every production closure must run in some test (closures count as functions), and every `?` needs a test that takes its error path.
- Test-only code is not measured (C12), via cargo-llvm-cov's default exclusions: each module's unit tests live in a sibling file, declared as `#[cfg(test)] #[path = "<module>_tests.rs"] mod tests;` (e.g. `src/timefmt_tests.rs`, `src/os/launchd_tests.rs`), so they still reach private items; fakes live in `src/tests/fakes.rs` (`#[cfg(test)] mod tests;` in `lib.rs`, `src/tests/mod.rs` declares `pub mod fakes;`); integration tests live in `tests/`. Production code is never named `*_tests.rs` or placed under a `tests/` directory. Below, "tests in Task N" always means these files.
- Generic functions: llvm-cov counts regions per monomorphized instance, not merged, so every branch of a generic body must be covered by one instantiation. Keep branches out of generic helpers; `cli::run` takes `&mut dyn Write` (one instance).
- Functions taking `&mut impl Write` are called from `cli::run` with `&mut out` (`out: &mut dyn Write`; the reborrow is needed because `impl Write` is `Sized`).
- Every module a task adds is declared `pub mod` in `src/lib.rs` (or `src/os/mod.rs`) in that task, so items whose consumer comes later are not dead code; those files are implicitly in every task's file scope.
- Signatures stay within clippy's 7-argument limit by grouping adapters into structs (`RestartCtx`, `Deps`, `CheckDeps`, defined in Tasks 8–10); no `#[allow(clippy::...)]`.
- `cargo fmt --all --check`; `cargo clippy --all-targets -- -D warnings`.
- Absolute paths: `/bin/launchctl`, `/usr/bin/log`, `/usr/bin/logger`.
- fseventsd path (F1): `/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/FSEvents.framework/Versions/A/Support/fseventsd`; label `com.apple.fseventsd`.
- Own label `local.fseventsd-watchdog`; binary `/usr/local/libexec/fseventsd-watchdog`; plist `/Library/LaunchDaemons/local.fseventsd-watchdog.plist`; log `/var/log/fseventsd-watchdog.log`; lock: the file `lock` inside the directory `/var/run/fseventsd-watchdog/` (root-owned, mode 0700, created by the daemon at start; spec C13, WU-14). `Config` holds it as `lock_dir` + `lock_name` (it replaced `lock_path`, and `acquire_lock(dir, name, owner_uid)` replaced `acquire_lock(path, owner_uid)`; later mentions of `lock_path` in this plan are historical).
- Constants: tick 60 s; warning poll every 2nd tick; threshold `1 << 30` bytes, 2 consecutive readings; cooldown 900 s from SIGTERM; WARN if > 4 restarts within 7200 s; minimum age 60 s; window overlap 60 s, minimum window 300 s, never before current fseventsd start; startup search deadline 120 s, retry ≥ 600 s apart; `log show` deadline 60 s; `launchctl` deadline 10 s; output cap 1 MiB per stream; SIGTERM wait 10 s polling 250 ms; SIGKILL wait 5 s; relaunch poll 1 s within the 50 s post-SIGTERM budget (no poll starts when less than `launchctl` deadline remains); whole post-SIGTERM part ≤ 50 s monotonic; status line every 3600 s; `--check` log staleness 7200 s; `--check` warning window `--last 10m`.
- Children: `env_clear()` then `PATH=/usr/bin:/bin` only; argv only; own process group (`CommandExt::process_group(0)`); kill with `killpg` only after asserting pgid > 1.
- Never `sudo`, never run `scripts/install.sh`. Tests never signal anything they did not spawn; tests that run the real daemon or `--check` panic with a message if `geteuid() == 0`.
- Log line: `<RFC3339 UTC Z> <LEVEL> <event> key=value ...`; LEVEL ∈ `INFO|WARN|ERROR`; event ∈ `start status restart restarted skip deferred rate error stop` (as in the spec's vocabulary).
- Exit codes: daemon 0 on SIGTERM, 1 if another instance holds the lock; `--check` 0/1, usage 2.

## Follow-ups folded in (settled here)

oxk.3 hints, .16 `--check` FAIL rules, .17 verbose via traits, .18 lock messages, .19 install.sh checks, .20 escaping, .24 uid 0, .26 top-level pid, .28/.37/.27/.7 README, .29 streaming `--check` lines, .30 probe retry, .31 injectable config, .33 `Pid` > 1, .35 collapse repeats, .36 parser, .38 per-field snapshot, .39 act once per attempt, .40 exit codes, .41 tick scheduling + `writeln!`, .22 startup-search backoff, .25 window bound / no burst. Left open (not in this plan): .21 recent errors in `--check`, .23 seed cooldown from log / panic policy, .32 CI fallback (only if CI proves it necessary), .34 artefact hash, .42 `--check` reads only the log tail, .43 `--check` honours SIGTERM.

## Review Focus

1. **Wake from sleep**: wall clock jumps hours, monotonic barely moves. Expected: one tick, no burst of missed ticks; the window starts no earlier than fseventsd's start. Test in Task 9 (`wake_from_sleep_runs_one_tick_and_bounds_window`).
2. **fseventsd relaunches on its own between ticks** (new PID) while a size count or deferred warning is pending. Expected: counter and deferred warning dropped with a log line; nothing signalled. Test in Task 9 (`target_change_resets_counter_and_drops_deferred`).
3. **Message text that looks like a header** (`... fseventsd[1234:5] ...` inside a message, or a continuation line). Expected: PID comes only from the line's own header; continuation lines ignored. Test in Task 5 (`pid_comes_from_header_not_message`).
4. **fseventsd between instances**: `launchctl print` shows the job without a `pid =` line. Expected: `Ok(None)` and a `skip` log line, not an error. Test in Task 4 (`no_pid_line_is_not_running`).
5. **Watchdog started during a stall**: the startup search times out. Expected: the normal 2-minute search still runs every poll; startup search retried ≥ 600 s later. Test in Task 9 (`startup_search_timeout_does_not_block_poll`).

---

## File structure

```
Cargo.toml
src/lib.rs            module list only
src/main.rs           SIGTERM handler + calls cli::run (thin); created in Task 11 only
src/config.rs         Config struct, PRODUCTION const, timing constants
src/types.rs          Pid, UtcMicros, Target, OsError (+hint), Sig
src/timefmt.rs        compact timestamp parse, RFC 3339 / --start formatting
src/logline.rs        Level, Event, LogLine builder, escaping, Logger
src/runner.rs         child runner
src/traits.rs         the five traits + their data types
src/os/mod.rs
src/os/launchd.rs     RealLaunchd + parse_job (pure)
src/os/logsearch.rs   RealLogSearch + parse_records (pure)
src/os/procs.rs       RealProcs: shims + map_* (pure)
src/os/signals.rs     RealSignals: shim + map_kill (pure)
src/os/clock.rs       RealClock
src/os/lock.rs        acquire_lock: shims + classify_lock (pure)
src/restart.rs        restart sequence
src/watchdog.rs       Watchdog state + tick + run loop
src/check.rs          --check report
src/cli.rs            arg parsing + run()
src/tests/mod.rs      #[cfg(test)] test-support module (not measured)
src/tests/fakes.rs    fakes; each fake is added by the first task whose tests use it (Tasks 8, 9)
src/*_tests.rs, src/os/*_tests.rs   unit tests for the sibling module (not measured)
tests/cli.rs          built-binary tests
tests/os_contract.rs  real-command contract tests
tests/scripts.rs      installer/plist checks
launchd/local.fseventsd-watchdog.plist
scripts/install.sh  scripts/uninstall.sh
README.md
```

**Per-task gate rule:** every task must pass `cargo clippy --all-targets -- -D warnings` and the full coverage command on its own. Each task's named tests are a minimum: every production arm (each `Display`/`hint` arm, each `map_*` arm, each error path of a `?`) needs a test, and the gate decides. So nothing is created before something uses or tests it: `src/main.rs` appears only in Task 11; each fake appears in the first task whose tests use it. Work happens on a feature branch created at execution start (never on `main`); pushing follows the user's chosen execution flow.

---

### Task 1: Crate, config and core types

**Files:** Create `Cargo.toml`, `Cargo.lock` (committed: binary crate), `src/lib.rs`, `src/config.rs`, `src/config_tests.rs`, `src/types.rs`, `src/types_tests.rs`. (No `src/main.rs` yet: Cargo adds the binary target automatically when Task 11 creates it.)

**Interfaces — Produces:**
- `pub struct Pid(u32)`; `Pid::new(raw: i64) -> Option<Pid>` (None unless `raw > 1 && raw <= i32::MAX`); `Pid::get(self) -> u32`; `Display`.
- `pub struct UtcMicros(pub i64)` (µs since Unix epoch, `Ord`); `UtcMicros::secs(self) -> i64` (floor).
- `pub struct Target { pub pid: Pid, pub start: UtcMicros }` (`Eq`).
- `pub enum Sig { Term, Kill }`.
- `pub enum OsError { Errno { op: &'static str, errno: i32 }, Spawn { cmd: &'static str, errno: i32 }, Timeout { cmd: &'static str }, OutputCapped { cmd: &'static str }, Exit { cmd: &'static str, code: i32, stderr: String }, Parse { what: &'static str, detail: String } }` with `fn hint(&self) -> Option<&'static str>` (EPERM/EACCES → "the watchdog must run as root; reinstall with scripts/install.sh"; Timeout → "the system may be overloaded; it will retry") and `Display`; `PartialEq`, `Clone`.
- `pub struct Config { pub launchctl: &'static str, pub log: &'static str, pub fseventsd_label: &'static str, pub fseventsd_path: &'static str, pub own_label: &'static str, pub log_file: &'static str, pub lock_path: &'static str, pub lock_owner_uid: u32, pub fseventsd_image: &'static str /* "fseventsd", the basename parse_records matches */, pub predicate: &'static str, pub launchctl_deadline: Duration, pub log_deadline: Duration, pub startup_deadline: Duration, pub output_cap: usize }` and `pub const PRODUCTION: Config` with the Global Constraints values; `predicate` = `processImagePath == "<F1>" AND eventMessage BEGINSWITH "event table has grown too large"` built with `concat!` over a `macro_rules! f1_path { () => { "/System/…/fseventsd" } }` literal (a `const` cannot go in `concat!`); `fseventsd_path` uses the same macro.
- Timing constants in `config.rs` as `pub const` (`TICK`, `THRESHOLD_BYTES`, `COOLDOWN`, … names from Global Constraints).

- [ ] **Step 1: Failing tests** in `src/types_tests.rs`: `pid_rejects_0_1_negative_and_overflow` (`Pid::new(0)`, `(1)`, `(-1)`, `(i64::from(i32::MAX)+1)` are None; `Pid::new(2).unwrap().get()==2`); `secs_floors_negative` (`UtcMicros(-1).secs()==-1`); `hints` (Errno EPERM=1 and EACCES=13 give the root hint; Timeout gives the overload hint; Parse gives None); `display_names_op_and_errno`. In `src/config_tests.rs`: `production_values` asserts every PRODUCTION field against Global Constraints and that `predicate` contains the F1 path.
- [ ] **Step 2:** `cargo test` → fails to compile (types missing).
- [ ] **Step 3:** Implement. `Cargo.toml`: `[package] name = "fseventsd-watchdog" edition = "2024"`, `[lib] name = "fseventsd_watchdog"`, `[dependencies] libc = "0.2.191"`.
- [ ] **Step 4:** `cargo test && cargo clippy --all-targets -- -D warnings` → pass.
- [ ] **Step 5:** Commit `feat: crate skeleton, config and core types`.

### Task 2: Timestamps

**Files:** Create `src/timefmt.rs`, `src/timefmt_tests.rs`.

**Interfaces — Produces:** `parse_compact(s: &str) -> Option<UtcMicros>` (exactly `YYYY-MM-DD HH:MM:SS.mmm`, 23 bytes, read as UTC); `format_rfc3339(t: UtcMicros) -> String` (`2026-12-09T17:30:02Z`, seconds precision); `format_start_arg(t: UtcMicros) -> String` (`2026-12-11 17:11:54+0000`); `parse_rfc3339(s: &str) -> Option<UtcMicros>` (exactly `YYYY-MM-DDTHH:MM:SSZ`, used by `logline::parse_line`; tests: round trip with `format_rfc3339`, rejects bad shapes); `round_trip_property` formats the compact form with a helper in `src/timefmt_tests.rs` (test-only); days-from-civil / civil-from-days, no crate.

- [ ] **Step 1: Failing tests:** `parses_observed_record` (`"2026-12-11 14:23:50.325"` → `UtcMicros(1_796_999_030_325_000)`); `rejects_bad_shapes` (6-digit fraction, missing fraction, `T` separator, month 13, day 32, non-digits, trailing chars → None); `leap_day_and_epoch` (`"2024-02-29 00:00:00.000"`, `"1970-01-01 00:00:00.000"` → 0); `rfc3339_round` (`format_rfc3339(UtcMicros(1_796_999_030_325_000)) == "2026-12-11T14:23:50Z"`); `start_arg_has_utc_offset` (`== "2026-12-11 14:23:50+0000"`); `round_trip_property` over 1000 evenly spaced instants 1970–2100: `parse_compact(format(x))` == x truncated to ms.
- [ ] **Step 2:** run → fail. **Step 3:** implement (Hinnant's days_from_civil). **Step 4:** pass. **Step 5:** commit `feat: UTC timestamp parsing and formatting`.

### Task 3: Log lines

**Files:** Create `src/logline.rs`, `src/logline_tests.rs`.

**Interfaces — Produces:** `pub enum Level { Info, Warn, Error }`; `pub enum Event { Start, Status, Restart, Restarted, Skip, Deferred, Rate, Error, Stop }`; `pub struct LogLine` with `LogLine::new(at: UtcMicros, level: Level, event: Event) -> LogLine`, `.kv(self, key: &'static str, value: impl Display) -> LogLine`, `.hint(self, h: Option<&'static str>) -> LogLine` (adds `hint="..."` when Some), `.render(&self) -> String`; `pub fn write_line(w: &mut impl Write, line: &LogLine)` which does `let _ = writeln!(w, ...)` (never panics, never `println!`); `pub fn parse_line(s: &str) -> Option<ParsedLine { at: UtcMicros, level, event, fields: Vec<(String,String)> }>` (used by `--check`).

Escaping rule: a value is double-quoted if it is empty or contains space, `"`, `\`, `=` or any char < 0x20 or 0x7f; inside quotes `\"`, `\\`, `\n`, `\r`, `\t`, other controls `\xNN`.

- [ ] **Step 1: Failing tests:** `renders_spec_example` (`2026-12-09T17:30:02Z INFO restart reason=warning pid=56148`); `quotes_and_escapes` (value `a "b"\nc` → `"a \"b\"\nc"` rendered as backslash-n, and the rendered line contains no `\n` byte); `escape_round_trips_through_parse_line` for values with space, quote, backslash, newline, `\x01`, `=`; `forged_restart_line_in_value_stays_one_line`; `parse_line_rejects_garbage`; `write_line_ignores_write_errors` (a `Write` that always errors; no panic).
- [ ] **Steps 2–5:** run → fail; implement; pass; commit `feat: structured, escaped log lines`.

### Task 4: Child runner, traits, Launchd adapter

**Files:** Create `src/runner.rs`, `src/runner_tests.rs`, `src/traits.rs`, `src/os/mod.rs`, `src/os/launchd.rs`, `src/os/launchd_tests.rs`, `tests/os_contract.rs`.

**Interfaces — Produces:**
- `runner::ChildOutput { pub status: i32, pub stdout: String, pub stderr: String, pub elapsed: Duration }` (lossy UTF-8).
- `runner::run(cmd: &'static str, args: &[&str], deadline: Duration, cap: usize, stop: Option<&AtomicBool>) -> Result<ChildOutput, OsError>`. `stop: None` = ignore the stop flag (restart sequence). Reads stdout and stderr on two scoped threads; polls `try_wait` every 10 ms; on deadline or stop: `killpg(pgid, SIGKILL)` (assert pgid > 1), wait, return `Timeout` (deadline) or `Timeout` with the same cmd (stop — the caller checks the flag). Output beyond `cap` on either stream → `OutputCapped` (child killed). Spawn failure → `Spawn { errno }`. Non-zero status is **not** an error here (callers decide).
- `traits.rs`:
  - `pub struct JobState { pub loaded: bool, pub pid: Option<Pid>, pub last_exit: Option<String>, pub raw: Vec<String> }` (`raw` = the parsed lines, for `--check --verbose`).
  - `pub trait Launchd { fn job(&self, label: &str) -> Result<JobState, OsError>; }`
  - `pub struct Snapshot { pub footprint: Result<u64, OsError>, pub start: Result<UtcMicros, OsError>, pub uid: Result<u32, OsError>, pub exe_path: Result<Vec<u8>, OsError> }`; `pub trait Procs { fn snapshot(&self, pid: Pid) -> Snapshot; fn is_alive(&self, pid: Pid) -> bool; }`
  - `pub trait Signals { fn send(&self, pid: Pid, sig: Sig) -> Result<(), OsError>; }`
  - `pub enum Window { Since(UtcMicros), Last(Duration) }`; `pub struct Match { pub pid: u32, pub at: UtcMicros }`; `pub struct SearchResult { pub matches: Vec<Match>, pub argv: Vec<String>, pub output: String, pub elapsed: Duration }`; `pub trait LogSearch { fn search(&self, window: Window, deadline: Duration, stop: Option<&AtomicBool>) -> Result<SearchResult, OsError>; }`
  - `pub trait Clock { fn monotonic(&self) -> Duration; fn wall(&self) -> UtcMicros; fn sleep(&self, d: Duration, stop: &AtomicBool) -> bool /* false if stopped */; fn sleep_uninterruptible(&self, d: Duration); }`
- `os::launchd::parse_job(stdout: &str, status: i32) -> Result<JobState, OsError>`: status 113 → `Ok(loaded:false)`; other non-zero → `Exit`; status 0 → loaded; `pid` from the line matching exactly `\tpid = <digits>` (one tab: top level only) via `Pid::new`; `last_exit` from `\tlast exit code = <rest>`; a `pid` value that `Pid::new` rejects → `Parse`.
- `os::launchd::RealLaunchd<'a> { pub cfg: &'a Config, pub stop: &'a AtomicBool }` implements `Launchd` via `runner::run(cfg.launchctl, ["print", "system/<label>"], cfg.launchctl_deadline, cfg.output_cap, Some(stop))`.

- [ ] **Step 1: Failing tests.** Runner (in `src/runner_tests.rs`; the timing-dependent `deadline_kills_and_reaps_group` poll stays inside this test-only file), using fake executables written by the test into a unique temp dir (`#!/bin/sh` scripts, `chmod 755`; `cmd` arg must be `&'static str`, so tests `Box::leak` the path): `normal_output`, `nonzero_exit_is_ok_with_status`, `deadline_kills_and_reaps_group` (script `sleep 30 & sleep 30`; deadline 200 ms; returns Timeout in < 2 s; the background `sleep`'s pid, echoed to a file, is gone or a zombie — poll `kill(pid,0)` up to 1 s, since a reparented zombie still answers until launchd reaps it), `output_over_cap_is_error` (`yes | head -c 2000000`, cap 1 MiB), `missing_executable_is_spawn_error`, `stop_flag_interrupts_wait`, `stop_none_ignores_flag` (flag set, `sleep 0.3` completes Ok), `env_is_cleared` (fake prints `$PATH|$HOME|$USER|$LLVM_PROFILE_FILE` → exactly `/usr/bin:/bin|||`; `/bin/sh` itself adds PWD/SHLVL/_, so do not compare whole `env` output). `parse_job`: `parses_running_job` (fixture = the real output captured 2026-12-11, trimmed: `state = running`, `\tpid = 32084`, nested `\t\tpid = 9` line ignored, `last exit code = 0`); `no_pid_line_is_not_running` (Review Focus 4); `status_113_is_not_loaded`; `other_status_is_exit_error`; `pid_1_is_parse_error`; `real_launchd_runner_error_propagates` (test `Config` with a missing `launchctl` path). Contract test in `tests/os_contract.rs` (via the lib API with `PRODUCTION`): `launchctl_fseventsd_has_pid_and_path` (real `RealLaunchd.job("com.apple.fseventsd")` → `loaded && pid.is_some()`; Task 6 adds the path assertion).
- [ ] **Step 2:** run → fail. **Step 3:** implement. **Step 4:** `cargo test` pass. **Step 5:** commit `feat: child runner, traits, launchd adapter`.

### Task 5: Log search adapter

**Files:** Create `src/os/logsearch.rs`, `src/os/logsearch_tests.rs`; modify `tests/os_contract.rs`.

**Interfaces — Produces:**
- `parse_records(out: &str, image: &str) -> Vec<Match>`: a line is a record iff it is `<23-byte compact ts> <type 1–2 chars, padded to 2> <image>[<pid digits>:<tid hex>] ` — where `<image>` is the basename (`fseventsd` or, in the contract test, `logger`); anything after the `]` is ignored (`[subsystem:category]` or `(library)`, oxk.36). All other lines ignored.
- `build_args(window: &Window, predicate: &str) -> Vec<String>`: `["show","--style","compact","--timezone","UTC", ("--start", format_start_arg(t)) | ("--last", "<secs>s"), "--predicate", predicate]`.
- `RealLogSearch<'a> { pub cfg: &'a Config, pub predicate: &'a str, pub image: &'a str }` implements `LogSearch`; non-zero status → `Exit`.
- `pub fn poll_since(now: UtcMicros, last_success: Option<UtcMicros>, target_start: UtcMicros) -> UtcMicros` = `max(target_start, min(last_success.map_or(now, |t| t − 60 s), now − 300 s))` (the spec's window rule; Task 9 and the contract test both use it).
- `pub fn is_record_header(line: &str) -> bool`: 23-byte compact ts, space, type, space(s), then any process name (may contain spaces) followed by `[<digits>:<hex>]`. `parse_records` uses it and then requires the name == image.

- [ ] **Step 1: Failing tests:** `parses_incident_line` (F9 line → pid 56148, `at` = 14:23:50.325); `ignores_header_and_filtering_lines`; `pid_comes_from_header_not_message` (Review Focus 3: a `logger[7]` record whose message contains `fseventsd[1234:5]`, plus a continuation line starting with `fseventsd[99:1]` → no fseventsd match); `activity_record_with_library_parens` parses; `wrong_image_ignored`; `build_args_since_has_offset` (contains `"2026-12-11 17:11:54+0000"`, `--timezone UTC`); `build_args_last`; `poll_since_table` (no last success → now−300 s; last success 10 min ago → that −60 s; target start later than both → target start); `header_allows_spaces_in_name`; `real_logsearch_nonzero_exit_is_error` and `real_logsearch_spawn_error` (test `Config` with a fake `log` script / missing path). Contract tests (each guarded: skip with `eprintln!` only if `/usr/bin/log` is missing — never on macOS): `real_predicate_runs` (production predicate, `Last(120s)`, Ok); `real_records_parse_or_are_known` (`log show --style compact --timezone UTC --last 10s` raw via `runner::run` with a 64 MiB cap (30 s measured 4–8 MB on this Mac, above the production 1 MiB cap): every stdout line either satisfies `is_record_header` (names with spaces like `iStat Menus Menubar[3421:470d]` included), is the `Timestamp               Ty Process[PID:TID]` column header, or is a continuation line that does not start with a 23-byte timestamp; any line that starts with a timestamp but fails `is_record_header` fails the test); `logger_probe_round_trip` (oxk.30: write `fswd-probe-<pid>-<nanos>` with `/usr/bin/logger`; then loop up to 10 s: `RealLogSearch { predicate: "process == \"logger\" AND eventMessage == \"<probe>\"", image: "logger" }.search(Window::Since(poll_since(wall_now, None, wall_now − 3600 s)))`; assert one match whose `at` is within 5 s of the wall clock taken at write time).
- [ ] **Steps 2–5:** fail; implement; pass (incl. `cargo test --test os_contract`); commit `feat: unified log search adapter`.

### Task 6: Procs and Signals adapters

**Files:** Create `src/os/procs.rs`, `src/os/procs_tests.rs`, `src/os/signals.rs`, `src/os/signals_tests.rs`; modify `tests/os_contract.rs`.

**Interfaces — Produces:**
- Shims (branch-free, `unsafe`): `rusage_raw(pid: i32) -> (i32 /*rc*/, i32 /*errno*/, u64 /*ri_phys_footprint*/)`; `bsdinfo_raw(pid) -> (i32, i32, u64 /*pbi_start_tvsec*/, u64 /*pbi_start_tvusec*/, u32 /*pbi_uid*/)` (libc declares them u64); `pidpath_raw(pid) -> (i32, i32, Vec<u8>)`; `kill_raw(pid: i32, sig: i32) -> (i32, i32)`. Errno read via `std::io::Error::last_os_error().raw_os_error().unwrap_or(0)`.
- Pure: `map_footprint(rc, errno, v) -> Result<u64, OsError>`; `map_bsdinfo(rc, errno, sec, usec, uid) -> (Result<UtcMicros,_>, Result<u32,_>)` (success iff `rc == size_of::<proc_bsdinfo>()`; any other rc → `Errno { op, errno }` with the shim's errno: as non-root, fseventsd gives rc=0 with errno EPERM); `map_path(rc, errno, buf) -> Result<Vec<u8>, OsError>` (truncate to `rc`); `map_kill(rc, errno) -> Result<(), OsError>`.
- `RealProcs` implements `Procs` (per-field results, oxk.38; `is_alive` = `kill(pid, 0) == 0 || errno == EPERM`); `RealSignals` implements `Signals`.

- [ ] **Step 1: Failing tests:** pure maps with injected values: success, `rc=-1 errno=EPERM`, `rc=0 errno=EPERM` bsdinfo → `Errno{EPERM}` (the real non-root case), path truncation, kill ESRCH. Real-target tests: `own_process_snapshot` (own pid: footprint > 0, start within the last hour and ≤ now, uid == `getuid()`, exe_path == `std::env::current_exe()?.canonicalize()?` bytes); `is_alive_eperm_arm` (`is_alive(Pid 1)` as non-root → true via EPERM); `kill_signal_sent` (`Sig::Kill` on a spawned sleep → signal 9); `spawned_sleep_snapshot_and_term` (spawn `/bin/sleep 30`; snapshot start ≥ test start − 1 s; `RealSignals.send(Term)` → child exits with signal 15; `is_alive` false after reap); contract `fseventsd_path_matches_f1` (real launchd pid → `RealProcs.snapshot(pid).exe_path == F1`; footprint and start are `Err(Errno{errno: EPERM})` when non-root — assert that shape).
- [ ] **Steps 2–5:** fail; implement; pass; commit `feat: process info and signal adapters`.

### Task 7: Clock and single-instance lock

**Files:** Create `src/os/clock.rs`, `src/os/clock_tests.rs`, `src/os/lock.rs`, `src/os/lock_tests.rs`.

**Interfaces — Produces:**
- `RealClock { origin: Instant }` with `pub fn new()` and `impl Default for RealClock` (delegates to `new`; satisfies clippy's `new_without_default`, and being `pub` it is not dead code before Task 11); tested: `new`, `default`, `wall`, `monotonic`, a full uninterrupted `sleep`; `sleep` in slices ≤ 250 ms checking `stop` (`Ordering::SeqCst`); `wall` from `SystemTime` (µs). Doc comment: `Instant` pauses during system sleep, deliberately (cooldown stretches; conservative).
- `pub struct LockStat { pub is_regular: bool, pub uid: u32, pub mode: u32, pub nlink: u64 }`; `pub enum LockCheck { Ours, NotOurs(&'static str /*reason*/) }`; `classify_lock(st: &LockStat, owner_uid: u32) -> LockCheck` (Ours iff regular, uid == owner, `mode & 0o077 == 0`, nlink == 1; never chmods).
- `pub enum LockOutcome { Held(OwnedFd), Contended, Unlocked(String /*reason*/) }`; `acquire_lock(path: &str, owner_uid: u32) -> LockOutcome`: `open(O_RDWR|O_CREAT|O_NOFOLLOW|O_CLOEXEC, 0o600)` → error → `Unlocked("not running as root; the lock is skipped")` for EACCES/EPERM, else `Unlocked(<errno text>)`; `fstat` → `classify_lock` → NotOurs → `Unlocked(reason)`; `flock(LOCK_EX|LOCK_NB)` → EWOULDBLOCK → `Contended`. Shims branch-free; mapping pure (`map_open`, `map_flock`).

- [ ] **Step 1: Failing tests:** `classify_lock` table (ours; group bit; other bit; wrong uid; nlink 2; directory). Real temp-dir tests with `owner_uid = getuid()`: `first_acquire_holds`, `second_acquire_is_contended` (same process, second fd → flock EWOULDBLOCK on macOS), `released_on_drop`, `loose_mode_is_unlocked_not_chmodded` (pre-create 0644; mode unchanged afterwards), `hard_link_is_unlocked`, `symlink_is_unlocked` (O_NOFOLLOW → ELOOP), `unwritable_dir_is_not_root_hint` (asserts `geteuid() != 0` first; `/var/run/fswd-test-<pid>.lock` as non-root → `Unlocked("not running as root; ...")`). `RealClock`: `sleep_returns_early_on_stop` (flag set by another thread after 100 ms; 5 s sleep returns false in < 1 s); `sleep_uninterruptible_ignores_stop`.
- [ ] **Steps 2–5:** fail; implement; pass; commit `feat: clock and root-only single-instance lock`.

### Task 8: Restart sequence

**Files:** Create `src/restart.rs`, `src/restart_tests.rs`, `src/tests/mod.rs`, `src/tests/fakes.rs`.

**Interfaces — Consumes:** traits, `Config`, `logline`. **Produces:**
- Fakes (used here and in Tasks 9–10): `FakeLaunchd` (queue of `Result<JobState, OsError>` per label; repeats the last; optional per-call clock advance), `FakeProcs` (map `Pid -> Snapshot`, alive set that can change after N `is_alive` calls), `FakeSignals` (records `(Pid, Sig)`; can be told to fail), `FakeClock` (`Cell` monotonic + wall; `sleep` advances both by `d` and returns `!stop`; `advance_wall(d)`). Fakes keep their state behind `Rc<RefCell<..>>`/`Rc<Cell<..>>` handles and are `Clone`, so a test keeps a clone to inspect calls after the code under test takes ownership (`Deps` owns its adapters), and `FakeLaunchd` holds a clone of the `FakeClock`. Task 9 adds the ability to set the stop flag when monotonic passes a given time. Every fake method must be exercised by some test in the task that adds it.
- `pub enum RestartOutcome { Relaunched { new_pid: Pid, after: Duration }, NotBack, Aborted { reason: String, term_sent: bool }, SignalFailed(OsError) }`; `pub fn sent_term(&self) -> bool` (true for Relaunched, NotBack, SignalFailed, and Aborted with `term_sent`): the caller starts the cooldown and counts toward the rate warning iff this is true; `pub fn verify_identity(cfg: &Config, l: &impl Launchd, p: &impl Procs, t: &Target) -> Result<(), String>` (launchd pid == t.pid; exe_path == `cfg.fseventsd_path` bytes; start == t.start; uid == 0 (oxk.24); any field error → Err with the field name); `pub struct RestartCtx<'a, L: Launchd, P: Procs, S: Signals, C: Clock> { pub cfg: &'a Config, pub launchd: &'a L, pub procs: &'a P, pub signals: &'a S, pub clock: &'a C }`;  `pub fn restart(ctx: &RestartCtx<..>, t: &Target, reason: &str, footprint: Option<u64>, log: &mut impl Write) -> RestartOutcome`.

Sequence (spec "Restart sequence" + "Stopping"): verify (mismatch → `skip reason=identity detail=<reason>` line, `Aborted { term_sent: false }`, no signal) → write the `restart reason=<reason> pid=… footprint_mib=…` line → SIGTERM (`restart` is logged here and only here, so `--check` never sees a restart that was not attempted) → from here use `sleep_uninterruptible` and `Launchd` calls made with the stop flag ignored (the `Launchd` impl passed in is constructed with a never-set flag by the caller) → poll every 250 ms up to 10 s for exit, where "still alive" means `is_alive(pid)` and the snapshot's `start == t.start` (identity, not bare PID) → if alive: verify again → SIGKILL → wait ≤ 5 s → poll `job(fseventsd_label)` every 1 s until a pid ≠ t.pid or the 50 s deadline measured from SIGTERM by `clock.monotonic()`; a poll is not started when less than `cfg.launchctl_deadline` remains, so a slow `launchctl` cannot push past 50 s. Logs `restarted new_pid=… after_ms=…` (INFO) or `error what=relaunch` with hint "launchd normally relaunches it within seconds; if this persists, reboot".

- [ ] **Step 1: Failing tests (fakes + FakeClock):** `identity_mismatch_each_field_aborts_without_signal` (pid, path, start, uid, launchd error — table; asserts no `restart` line, `term_sent == false`, `sent_term() == false`); `restart_line_written_immediately_before_term`; `term_exits_then_relaunch`; `term_ignored_then_kill` (alive for > 10 s; second identity check passes; Kill sent); `identity_changes_before_kill_aborts_kill` (`Aborted { term_sent: true }`, `sent_term()`); `never_relaunches_is_notback_within_50s` (monotonic at return − at SIGTERM ≤ 50 s even when each fake launchctl call advances the clock by 10 s); `signal_error_is_signalfailed`; `kill_send_fails`; `still_alive_after_kill_goes_to_relaunch_poll`; `pid_reused_during_term_wait_counts_as_exited` (same pid, different start).
- [ ] **Steps 2–5:** fail; implement; pass; commit `feat: guarded restart sequence`.

### Task 9: Watchdog decisions and loop

**Files:** Create `src/watchdog.rs`, `src/watchdog_tests.rs`; modify `src/tests/fakes.rs` (add `FakeLogSearch`: records each `Window` asked for; returns queued results).

**Interfaces — Produces:** `pub struct Deps<L: Launchd, R: Launchd, P: Procs, S: Signals, G: LogSearch, C: Clock> { pub launchd: L, pub restart_launchd: R, pub procs: P, pub signals: S, pub search: G, pub clock: C }`; `pub struct Watchdog<'a, L, R, P, S, G, C, W: Write>` with `pub fn new(cfg: &'a Config, deps: Deps<L, R, P, S, G, C>, stop: &'a AtomicBool, out: W) -> Self` (`restart_launchd` is the stop-ignoring instance passed to `restart`; in production a `RealLaunchd` built with a never-set flag); `pub fn tick(&mut self)`; `pub fn run(&mut self) -> i32` (writes `start` line incl. version and config summary; checks the stop flag before every tick; loops `tick` with monotonic next-tick scheduling — if more than one tick behind, `next = now + TICK` (no burst, oxk.41); `sleep(until next, stop)`; on stop writes `stop` and returns 0).

State and rules (spec "Trigger 1", "Trigger 2", "Safety rails"):
- target = `job(fseventsd_label)` pid + `snapshot.start`; Err/None → `skip` line, clear per-target state. If `snapshot.start` is an error (always the case when not root: EPERM), there is no target: log `ERROR error what=start` with the root hint once (repeat collapsing applies), and skip both triggers this tick.
- Target change → reset size counter, drop deferred warning (logged `skip reason=target_changed`) (Review Focus 2).
- Size: footprint > `THRESHOLD_BYTES` twice in a row for same target → candidate.
- Warning: every 2nd tick: `Since(poll_since(now, last_success, target.start))` (Task 5); on success set `last_success = wall at search start`; matches with pid == target pid and `at.secs() >= start.secs()` → candidate; others → `skip reason=stale`. Startup search: `Since(target.start)` with `startup_deadline`, first tick, then retried no sooner than 600 s after the last attempt; normal poll runs on every poll tick regardless (Review Focus 5); dropped if target changes.
- Act once per attempt (oxk.39): after a SIGTERM to target T for a warning, warnings for T are ignored (`skip reason=already_acted`).
- Gates in order: min age (wall − start ≥ 60 s; else `skip reason=min_age age_s=<n>` once per tick) → cooldown (monotonic since last SIGTERM ≥ 900 s; else `deferred` once per tick, warning remembered as target). A warning candidate stays pending (for the same target) until a restart sends SIGTERM (`sent_term()`) or the target changes, so one skipped by min age or an `Aborted{term_sent:false}` is acted on at the next tick that passes the gates → identity (inside `restart`). Then call `restart(…, reason, footprint, …)`; start the cooldown and record the rate entry iff `outcome.sent_term()`. A stop flag set before `restart` is called abandons the attempt; once called, `restart` runs to completion.
- Rate: keep SIGTERM monotonic times; if > 4 within 7200 s log `WARN rate restarts=<n> window_s=7200`.
- Errors: an error whose `Display` equals the previous tick's for the same source is not re-logged; count repeats; the hourly `status` line is `INFO status pid=<n> footprint_mib=<n> age_s=<n> repeats=<n>` (fields from the spec; `?` for an unavailable value); first success after errors logs `INFO status recovered=<source>` (oxk.35; refines the spec's "every error": the first occurrence of each error is logged, repeats are counted, none are lost).
- Non-root: footprint EPERM on the first tick logs `ERROR error what=footprint` with the root hint.

- [ ] **Step 1: Failing tests (all fakes):** `size_two_readings_restarts`, `size_one_reading_then_drop_resets`, `size_counter_resets_on_target_change`; `warning_for_current_target_restarts`, `warning_before_start_is_stale`, `warning_same_second_as_start_accepted`, `warning_wrong_pid_ignored`, `warning_acted_once_per_attempt`; `cooldown_defers_then_acts_when_over` (warning at t+5 min after a restart → `deferred`, restart at t+15 min); `deferred_dropped_on_target_change`; `min_age_blocks_young_process` (asserts the `skip reason=min_age` line); `warning_survives_min_age_and_acts_when_old_enough`; `warning_survives_aborted_identity_and_acts_next_tick`; `rate_warn_after_five_in_two_hours` (cooldown makes this reachable only via 5 restarts 15 min apart: assert WARN on the 5th); `window_never_before_target_start` and `window_widens_after_failed_search` (assert the exact `Window::Since` values requested from `FakeLogSearch`); `startup_search_timeout_does_not_block_poll` and `startup_retry_after_600s`; `wake_from_sleep_runs_one_tick_and_bounds_window` (Review Focus 1); `target_change_resets_counter_and_drops_deferred` (Review Focus 2); `launchd_error_skips_tick`; `repeated_error_logged_once_then_counted_then_recovered`; `hourly_status_line` (asserts `pid=`, `footprint_mib=`, `age_s=`, `repeats=`); `aborted_identity_starts_no_cooldown` (identity mismatch, then a valid candidate on the next tick restarts without waiting 15 min); `size_over_during_cooldown_logged_once_per_tick_then_acts`; `startup_search_dropped_on_target_change`; `launchd_none_logs_skip_with_relaunch_hint`; `footprint_eperm_first_tick_logs_root_hint`; `start_eperm_no_target_logs_root_hint_once` (the real non-root case); `no_rate_warn_when_five_restarts_span_over_two_hours`; `start_line_has_version_and_config`; `stop_during_search_logs_stop_without_timeout_error` (the stop flag interrupts a search → `Timeout` is not logged as an error; the loop logs `stop`); `stop_before_restart_abandons` and `stop_during_restart_completes_sequence` (stop flag set by `FakeClock` after SIGTERM: Kill/relaunch polling still happen; `run` returns 0 afterwards); `run_writes_start_and_stop_and_returns_0` (stop flag set from the fake clock after 3 ticks).
- [ ] **Steps 2–5:** fail; implement; pass; commit `feat: watchdog triggers, safety rails and loop`.

### Task 10: `--check`

**Files:** Create `src/check.rs`, `src/check_tests.rs` (uses the Task 8–9 fakes).

**Interfaces — Produces:** `pub struct CheckDeps<'a, L: Launchd, P: Procs, G: LogSearch, C: Clock> { pub launchd: &'a L, pub procs: &'a P, pub search: &'a G, pub clock: &'a C }`; `pub fn check(cfg: &Config, deps: &CheckDeps<..>, log_text: Result<String, OsError>, verbose: bool, out: &mut impl Write) -> i32` (0/1). Prints each sub-check line as soon as it is computed (oxk.29) as `format!("{:<14}{}  [{}]", name + ":", value, OK|FAIL)`, then `OK` or `PROBLEMS: a, b`. In verbose mode, detail lines indented 4 spaces under each, taken only from trait results (`JobState.raw`, `SearchResult.argv/output/elapsed`, snapshot fields) (oxk.17). Before the warning search print `    searching the log (up to 60 s)...` (always).

FAIL rules (oxk.16):
- watchdog job: FAIL if not loaded or no pid; hint "turn it on in System Settings → General → Login Items & Extensions, or reinstall".
- watchdog log: FAIL if unreadable, has no parseable line, or newest line older than 7200 s; hint "check the watchdog job line above".
- fseventsd: FAIL if not running or exe_path ≠ F1; value `pid=<n> age=<h>h<m>m` (age `?` if start unavailable).
- footprint: FAIL on error (EPERM hint "run with sudo") or > 1 GiB (value notes "the watchdog restarts it after two readings over 1 GiB").
- warning: OK `none in the last 10 min`; FAIL if a match for the current pid (value notes the watchdog acts within 2 min unless in cooldown); OK with `(old process)` for other pids; FAIL on search error.
- last restart: always OK; `none in log` or `<time UTC> reason=<r> cooldown_left≈<m>m (from log; an estimate)` (oxk.40).

- [ ] **Step 1: Failing tests (fakes):** `all_ok_exit_0` (full expected text pinned as a string literal), one `*_fails` test per FAIL rule asserting the line, the `PROBLEMS:` line, and that all six sub-check lines are still printed, `non_root_footprint_fails_with_sudo_hint`, `verbose_shows_raw_launchctl_and_log_argv`, `verbose_shows_identity_footprint_fraction_min_age_and_source_line` (the spec's full verbose list: identity checks, footprint bytes and fraction of 1 GiB, minimum-age state, the log line the last restart was read from, UTC labels), `last_restart_none`, `last_restart_estimate_from_escaped_line`.
- [ ] **Steps 2–5:** fail; implement; pass; commit `feat: --check report`.

### Task 11: CLI, main and built-binary tests

**Files:** Create `src/cli.rs`, `src/cli_tests.rs`, `src/main.rs`, `tests/cli.rs`.

**Interfaces — Produces:** `pub enum Mode { Daemon, Check { verbose: bool }, Version, Help }`; `pub fn parse_args(args: &[String]) -> Result<Mode, String>` (accepts `--check --verbose` in either order; anything else → Err(usage)); `pub fn run(cfg: &Config, args: &[String], stop: &AtomicBool, out: &mut dyn Write, err: &mut dyn Write) -> i32` (builds real adapters from `cfg`; `main` passes `&PRODUCTION`; reads `cfg.log_file` for `--check`; Daemon: `acquire_lock(cfg.lock_path, cfg.lock_owner_uid)`; Contended → ERROR line, hint "the installed watchdog is already running; use --check to inspect it", return 1; Unlocked → ERROR line with reason, continue; then `Watchdog::run`. `Held(fd)` binds the fd to a named local (`let _lock = fd;`, never `_` or `Held(_)`) that lives until `Watchdog::run` returns, so the flock is held for the whole loop). `main.rs`: `static STOP: AtomicBool`; `extern "C" fn on_term(_: c_int) { STOP.store(true, SeqCst) }`; install with `sigaction` (`// SAFETY:`; set `sa_sigaction = on_term as extern "C" fn(c_int) as *const () as usize`, since a direct `as usize` trips the `function_casts_as_integer` lint); `std::process::exit(cli::run(&PRODUCTION, &args, &STOP, &mut stdout().lock(), &mut stderr().lock()))`.

- [ ] **Step 1: Failing tests:** unit: `parse_args` table (none, `--check`, both orders of `--check --verbose`, `--verbose` alone → Err, `--version`, `--help`, `-x` → Err); with a test `Config` (temp `lock_path`, `lock_owner_uid = getuid()`, temp `log_file`, production commands): `daemon_contended_exits_1_with_hint` (test holds the lock first via `acquire_lock`), `daemon_held_runs_and_stops` (stop flag preset → writes `start` and `stop`, returns 0), `daemon_holds_lock_while_running` (run `cli::run` on a thread with the stop flag unset and `out` a shared buffer; once a `start` line appears (≤ 10 s), `acquire_lock(same path, getuid())` returns `Contended`; then set the stop flag; `run` returns 0 and `acquire_lock` now returns `Held`; this wait lives in `src/cli_tests.rs`, which is not measured), `check_reads_missing_log_file` and `check_reads_present_log_file` (so these branches never depend on whether the real watchdog is installed on this Mac); `run_version_help_usage` and `daemon_unlocked_continues` (a pre-created 0644 lock file → Unlocked → stop flag preset → returns 0), so every arm of `run` is also covered in the unit-test instantiation. Tests that run `--check` or the daemon assert `geteuid() != 0` first. Built binary (`env!("CARGO_BIN_EXE_fseventsd-watchdog")`, environment inherited so `LLVM_PROFILE_FILE` passes through; each test asserts `geteuid() != 0` first): `version_prints_crate_version`, `help_exit_0`, `usage_exit_2_on_stderr`, `check_as_user_exits_1_with_footprint_fail` (contains `footprint:` and `run with sudo`), `daemon_starts_and_stops_on_sigterm` (spawn in its own process group; read stdout until a line containing ` start ` (≤ 10 s); `kill(pid, SIGTERM)`; exits 0 within 2 s; stdout contains ` stop`; on overrun `killpg` the group and fail).
- [ ] **Steps 2–5:** fail; implement; pass; then run the full gate: `cargo llvm-cov --fail-under-lines 100 --fail-under-functions 100 --fail-under-regions 100` — fix gaps by adding tests (never exclusions); commit `feat: command line and daemon entry point`.

### Task 12: Install, uninstall, plist, README

**Files:** Create `launchd/local.fseventsd-watchdog.plist`, `scripts/install.sh`, `scripts/uninstall.sh`, `README.md`, `tests/scripts.rs`.

- Plist per spec "Install" (RunAtLoad, KeepAlive true, ProcessType Interactive, ExitTimeOut 60, Std{Out,Error}Path the log, ProgramArguments = binary path only). `plutil -lint` must pass.
- install.sh per spec "Install", plus: refuse if `EUID == 0` ("run as yourself from Terminal; it asks for sudo when needed") (oxk.19); refuse if stdin is not a terminal (`[ -t 0 ]`), explaining that sudo needs one (F13); after `bootstrap`, wait up to 10 s for a line containing ` start ` in the log, then run `sudo /usr/local/libexec/fseventsd-watchdog --check` by full path; summary uses full paths.
- uninstall.sh: idempotent, per spec.
- Reviewer checklist (the DoD accepts review for these; the adversarial reviewer checks each against spec "Install"): refuses when install dirs or parents are writable by non-root; bootout by plist path; binary installed to a temp name then `mv`; plain "the watchdog is not running" message if bootstrap fails after bootout; exits non-zero when `--check` fails; uninstall removes binary, plist and lock and keeps the log; binary installed root:wheel 0755 and plist root:wheel 0644; each step echoed; final summary names the binary path, log path, `--check` and uninstall.
- README: what it does and why; install from Terminal (not via an agent's `!`); `sudo /usr/local/libexec/fseventsd-watchdog --check` (and when to run it: after install, after a macOS update, when the Mac feels slow); Background Items notice; restart cost (Time Machine deep scan, watcher rescans); how to judge success (after the next warning: `restart reason=warning` then `restarted` within ~3 min, no stall); a manual `sudo` run while the watchdog is running exits with "already running" (if a manual copy grabs the lock first, the launchd copy exits and respawns until it is stopped); unsigned local build trust note; uninstall.

- [ ] **Step 1: Failing check** — add `tests/scripts.rs`: `scripts_parse` (`bash -n` on both scripts exits 0), `plist_lints` (`/usr/bin/plutil -lint`), `plist_values` (`/usr/bin/plutil -extract <key> raw` for Label, RunAtLoad, KeepAlive, ProcessType == `Interactive`, ExitTimeOut == 60, StandardOutPath and StandardErrorPath == the log path, ProgramArguments.0 == binary path and ProgramArguments has 1 element), `install_sudo_only_after_build` (first `sudo` line number > the `cargo build --release` line number); `install_has_euid_and_tty_guards` (script contains the EUID == 0 refusal and the `[ -t 0 ]` check, both before the build line).
- [ ] **Steps 2–5:** fail; write files; pass; commit `feat: installer, uninstaller, plist and README`.

### Task 13: Gate

- [ ] `cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo llvm-cov --fail-under-lines 100 --fail-under-functions 100 --fail-under-regions 100` → all pass locally.
- [ ] Push the feature branch and open a draft PR (per the user's execution choice; CI runs only on PRs and on `main`); CI on `macos-latest` green (including `os_contract`). If a contract test fails only on the hosted runner because of runner state, stop and report (oxk.32) — do not weaken the test.
- [ ] Before the PR: run `/self-reflect` and commit its knowledge-base and approved instruction edits on the branch (CLAUDE.md Pre-PR Knowledge Capture).
- [ ] Close the folded-in follow-ups listed above in BEADS when the PR merges (note the PR in each closing reason).
- [ ] Hand-off (not run by the agent): tell the user to run `scripts/install.sh` from Terminal and confirm `sudo /usr/local/libexec/fseventsd-watchdog --check` prints `OK` (spec Definition of Done acceptance).
