# fseventsd-watchdog: design

Date: 2026-12-09. Epic: `fseventsd-watchdog-oxk`. Source brief: `docs/brief.md`.

## Intent

On this Mac (Mac Studio, Apple silicon, 36 GB, macOS 26.6.2 build 25G83) `fseventsd` leaked to 37 GB,
mostly compressed and swapped, filled swap and stalled the machine (load ~450). A healthy
fseventsd uses a few MB. Restarting it frees the memory at once; launchd starts a fresh one.
Apple has acknowledged bugs (forums thread 849819) but shipped no fix.

The watchdog is a small root daemon that restarts fseventsd **before** the leak can hurt:
early, when fseventsd logs the message that precedes the permanent leak; and as a backstop,
when its memory footprint is clearly abnormal. It is also, by the user's choice, a test of
how metaswarm handles a Rust project (TDD, 100% coverage gate, reviews).

## Goals

- G1. Restart fseventsd within minutes of it logging `event table has grown too large`.
- G2. Restart fseventsd when its physical footprint stays above 1 GiB, catching runaways that never log the warning.
- G3. Never signal anything except the launchd-managed fseventsd that is running at that moment.
- G4. Leave a clear record of every decision to act (and every decision not to) in a log file.
- G5. Run unattended for months: survive its own errors, `log` hangs, missing fseventsd, and launchd restarts.

## Non-goals

- Notifying the logged-in user (deferred; see Follow-ups).
- Fixing fseventsd, Spotlight, Time Machine or Docker memory.
- `.fseventsd/no_log`, Spotlight exclusions (research found them weak).
- Running on other macOS versions or Intel Macs as a requirement (nothing should prevent it, but only this Mac is tested).
- Log rotation (volume is a few lines a day; see Operability).

## Anti-goals (failure even if it "works")

- AG1. Killing fseventsd in a loop, or so often that launchd throttles its relaunch and leaves the machine without it.
- AG2. Signalling the wrong process (PID reuse, a different fseventsd binary, a parse error).
- AG3. Making a stall worse: heavy CPU or I/O of its own, or being throttled itself while the machine struggles.
- AG4. A root binary that can be steered by its environment, arguments or files a non-root user controls.

## Constraints

- Rust (stable), edition 2024. Runtime dependency: `libc` only. Dev-dependencies are allowed.
- `libc` 0.2.x already declares everything needed for `target_os = "macos"`: `proc_pid_rusage`,
  `rusage_info_v4` (`ri_phys_footprint`, `ri_proc_start_abstime`), `RUSAGE_INFO_V4`, `proc_pidpath`,
  `PROC_PIDPATHINFO_MAXSIZE`, `proc_pidinfo`, `PROC_PIDTBSDINFO`, `proc_bsdinfo` (`pbi_start_tvsec`, `pbi_start_tvusec`), `kill`, `flock`, `sigaction` (verified in libc 0.2.191; all under `target_os = "macos"`). No hand-written `extern` blocks.
- `unsafe` only in the OS-adapter layer, each block with a `// SAFETY:` comment (CLAUDE.md). (`proc_pid_rusage` takes
  `*mut rusage_info_t`, so a `&mut rusage_info_v4` needs a pointer cast.)
- 100% lines, functions **and regions** under `cargo llvm-cov` (`.coverage-thresholds.json`). No coverage exclusions.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` clean.
- The agent never runs the installer or anything with sudo; the user does.
- `launchctl print` output is explicitly "NOT API" (`man launchctl`): parse defensively.

## Facts established (2026-12-09, this Mac)

- F1. fseventsd: `/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/FSEvents.framework/Versions/A/Support/fseventsd`, runs as root, launchd label `com.apple.fseventsd`, `keepalive`, `minimum runtime = 10`, `exit timeout = 5`, "exponential throttling" property (its behaviour is undocumented).
- F2. `launchctl print system/com.apple.fseventsd` works without root and contains `pid = N` while running.
- F3. `proc_pid_rusage(pid, RUSAGE_INFO_V4)` on fseventsd: **EPERM as uid 501, succeeds as root** (user ran a probe with sudo: `rc=0`, `ri_phys_footprint` 7.2 MiB vs top MEM 6.7 MB a moment later). `proc_pidpath` works without root.
- F4. The stored unified log held under ~6 hours of fseventsd messages. `/usr/bin/log show --last 10m` with the predicate took ~2 s wall / 0.4 s CPU; `--last boot` ~18 s / 7.6 s CPU (lightly loaded machine). Reading the log needs no root.
- F5. Compact-style output line: `2026-12-09 11:59:16.533 E  fseventsd[56148:f13bc0b] [com.apple.fsevents:daemon] <message>`. Output also has a `Filtering the log data using ...` line and a `Timestamp ...` header to skip.
- F6. Hixie (single observed case): warning at 17:30, 57 GB by 02:37 next day. Minutes of detection delay are cheap.
- F7. `man launchd.plist`: an unset `ProcessType` gets "light resource limits ... throttling its CPU usage and I/O bandwidth"; `Interactive` gets none.
- F8. zsh's builtin `log` shadows `/usr/bin/log`; always use absolute paths.
- F9. Live incident, 2026-12-11 (checked read-only by the agent): fseventsd PID 56148 (started 2026-12-09 16:13:56 UTC) logged `event table has grown too large. (filled 196608 / mask 0x3ffff)` at 14:23:50.325 UTC; by 17:16 UTC it showed 18 GB in `top` (15 GB compressed), swap 15.2 of 16 GB, load 87. The design's search found the warning; the decision walk-through (identity, age, cooldown) said restart. The user sent SIGTERM with sudo; launchd relaunched it within 10 s (new PID, ~2 MB) and swap fell to 9.7 GB. A watchdog would have acted at about 14:25 UTC, ~3 h earlier.
- F10. Under that load (load 87), a `log show` search over ~7.5 h of stored log (oldest fseventsd record 09:45 UTC) took 45 s wall / 20 s CPU.
- F11. `log show --start` reads a time without an offset as **local** time; `--start 'YYYY-MM-DD HH:MM:SS+0000'` is read as UTC (verified). Compact output with `--timezone UTC` prints `YYYY-MM-DD HH:MM:SS.mmm` (milliseconds, no offset).
- F12. `log` records its own invocation (args included) in the unified log, so a search on message text alone matches the search itself. Real-system tests that write a probe with `/usr/bin/logger` must also filter on the process (`process == "logger"`); the production predicate filters on `processImagePath`, so it is unaffected.
- F13. `sudo` cannot prompt for a password through a non-interactive shell (Claude Code's `!` prefix); the installer must be run from a real terminal.

## Approaches considered (for trigger 1, the log watch)

| | A. Poll the stored log (**chosen**) | B. Live `log stream` (Hixie) | C. Stream + periodic sweep |
|---|---|---|---|
| Delay | ≤ poll interval (2 min) | < 1 s | < 1 s |
| Code | one loop, one child per poll | reader thread, long-lived child, drop catch-up | most |
| Silent failure | none: each poll succeeds or errors visibly | stream can stall unnoticed | covered by sweep |
| Depends on stored log | yes, for 2–5 min | yes, for drop catch-up | yes |

The user chose **A** ("1A"), replacing the brief's "as Hixie's script does". The log source sits
behind a trait so B can be added later without touching the decision logic.

## Design

### Shape

One binary and one decision loop on one thread (the child runner may use short-lived reader threads). A `Watchdog` struct holds state and depends on five traits;
`main` builds it from the real adapters with compile-time constant paths.

```
main ──► Watchdog<P: Procs, S: Signals, L: Launchd, G: LogSearch, C: Clock>
           tick() every 60 s:
             1. fseventsd = launchd.current_pid()          (None / parse error → log, skip)
             2. size check   (every tick)
             3. warning check (every 2nd tick; at startup: search from the current fseventsd's start)
             4. hourly status line
```

Traits (names are the builder's call; responsibilities are fixed):

- **Launchd**: current fseventsd PID from `launchctl print system/com.apple.fseventsd` → `Ok(Some(pid))`, `Ok(None)` (not running), `Err` (unparseable / command failed / timed out). Also, for `--check`, the watchdog's own job state from `launchctl print system/local.fseventsd-watchdog` (loaded or not, pid, last exit status).
- **Procs**: for a PID, one snapshot call returning `footprint_bytes` (`ri_phys_footprint`), `start` (wall-clock start, seconds + microseconds, from `proc_pidinfo` `PROC_PIDTBSDINFO` `pbi_start_tvsec`/`pbi_start_tvusec`), `exe_path` (`proc_pidpath`); plus `is_alive`. The same `start` value serves both identity and the comparison with log timestamps.
- **Signals**: send SIGTERM / SIGKILL to a PID.
- **LogSearch**: run `log show` for a window (`Since(wall time)` for polls and the startup search, `Last(Duration)` for `--check`) and return the warning matches as `(pid, timestamp)`; also reports errors and timeouts.
- **Clock**: `monotonic_now` (cooldown, timeouts, tick scheduling, the 2-hour restart count), `wall_now` (UTC; process age, log windows), and `sleep`. The real sleep runs in slices of at most 250 ms and returns early when the stop flag (set by the SIGTERM handler) is set. A second, non-interruptible sleep exists for the restart sequence (see Stopping). Tests use a fake clock; no test sleeps for real except the adapter tests.

**Child processes.** Every external command (`launchctl`, `log`) runs through one shared runner: absolute path, argv (never a shell), `env_clear()` plus a fixed minimal environment, stdout/stderr read concurrently with the wait (so a full pipe cannot stall it) and capped at 1 MiB each (hitting the cap is an error: logged, and the search window is not advanced), a deadline after which the child is killed and reaped, and the stop flag checked while waiting. Deadlines: `launchctl print` 10 s; `log show` 60 s; startup search 120 s. A timeout is an error like any other: logged, retried next tick. Paths and deadlines come from one config struct with a `const` production value; tests construct their own (fake executables, short deadlines). Nothing in the environment or argv can reach that struct (AG4).

### Process identity

A target is `(pid, start_time)`, never a bare PID. Before any signal, re-read: launchd PID == target
pid, `exe_path` == F1 path, `start_time` == recorded start time. Any mismatch → log "not signalling"
with the reason, take no action. This closes PID reuse and the launchctl-to-kill gap (AG2), except for an accepted residual: macOS has no pidfd, so a microsecond window remains between the last check and `kill(2)`; exploiting it needs a root process's PID to be reused inside that window, which a non-root user cannot arrange.

### Trigger 1: warning

- Every 2 minutes: `log show --style compact --timezone UTC --start '<since, UTC, with +0000>' --predicate 'processImagePath == "<F1 path>" AND eventMessage BEGINSWITH "event table has grown too large"'`, where `<since>` is the wall-clock time of the last **successful** search minus 1 minute of overlap, never less than 5 minutes back, and never earlier than the current fseventsd's start time (nothing older can count, so the window cannot grow without bound after repeated failures, F10/AG3). So a delayed poll, a timed-out search or a long sleep widens the next window instead of leaving a gap.
- **Startup search.** At startup, the same search with `<since>` = the current fseventsd's start time (deadline 120 s), so a warning logged while the watchdog was down is not missed. Only warnings from the current process count anyway, so nothing older is needed. If it fails or times out, the normal 2-minute search still runs on every poll, and the startup search is retried at most every 10 minutes until it succeeds (F10: under heavy load it can take tens of seconds; retrying it every poll would add load during a stall, AG3). If fseventsd changes PID before it succeeds, it is dropped: the new process's lifetime is covered by the normal search.
- **Timestamps are UTC, both ways (contract; proven by the OS contract tests below).** Output: `--timezone UTC` so records print in UTC (without it `log show` prints offset-less local time). Input: `--start` carries an explicit `+0000` offset, because an offset-less `--start` is read as local time (F11) and would aim the window hours into the future, so every search would return nothing and count as success. Record timestamps are parsed as UTC with millisecond precision as observed (F11); the parser must accept exactly what the real `log show` prints, which a test against real output proves (days-from-civil arithmetic; no crate needed).
- **Parsing.** Only lines that fully match the compact record header (`<timestamp> <type> fseventsd[<pid>:<tid>] ...`) are records; the PID is taken from that header, never from message text. Other lines (the `Filtering the log data using ...` line, the column header, continuation lines) are ignored.
- A match counts only if its PID is the **current** fseventsd and its timestamp is not before that process's start, compared at one-second precision (start truncated to the second) so a warning logged in the first second is accepted. Stale lines from an old process are logged and ignored.
- Act once per target: remember the last target that was sent SIGTERM for a warning. "Sent" means delivered (`kill` succeeded). If the SIGTERM could not be sent, the warning stays pending and the target is not remembered, so the attempt is repeated when the cooldown ends (C7); the failed attempt still starts the cooldown and counts toward the restart rate. A SIGKILL that fails later does not undo a delivered SIGTERM.
- Subject to the shared cooldown below. A warning that arrives during the cooldown is remembered (as its target) and acted on when the cooldown ends, if that target is still the current fseventsd; otherwise it is dropped with a log line.
- `log show` timeouts and failures go through the shared runner (above); the next poll's window covers the gap.

### Trigger 2: size

- Every 60 s read `ri_phys_footprint`. Not RSS: RSS was 78 MB during the 37 GB leak.
- Restart after **two consecutive readings > 1 GiB for the same target**; the counter resets when the target changes or a reading is ≤ 1 GiB.
- Subject to the shared cooldown below. While suppressed, log each over-threshold reading once per tick; act on the first qualifying tick after the cooldown ends.
- `proc_pid_rusage` error → log it; if it fails at startup with EPERM, log loudly that the watchdog is not running as root. A failed read is not a reading: it keeps the count (user answer "A") and never starts a restart. The size trigger acts only on a tick whose own read succeeded and was > 1 GiB; a count built up during the cooldown is used by the next such tick.

### Safety rails (both triggers)

- **Shared cooldown**: no restart, from either trigger, within 15 minutes of the previous restart attempt (measured from when the previous SIGTERM was sent, successful or not). Worst case: 4 restarts an hour. If more than 4 restarts happen within any 2 hours, log a `WARN` line saying so (fseventsd is being restarted unusually often; look at the workload).
- **Minimum age**: never signal an fseventsd younger than 60 s (well above launchd's 10 s minimum runtime; guards AG1).
- **Restart sequence**: identity check → SIGTERM → poll every 250 ms up to 10 s for exit (alive check uses identity, not bare PID; a start time that cannot be read is neither "exited" nor "still the target", so the wait goes on) → if not known to have exited, identity check → SIGKILL → wait up to 5 s → poll launchctl once a second for a **new** instance (another PID, or the same PID with a different start time), within the 50 s limit counted from SIGTERM (no poll starts when less than the launchctl deadline remains). Log the outcome: new PID and time to relaunch, or an error that fseventsd has not come back (the watchdog cannot start it: `kickstart -k` fails under SIP).
- **Stopping.** SIGTERM sets a stop flag (the handler only stores to an atomic). The loop, sleeps and child waits check it and the daemon exits with status 0 within about a second. A restart sequence that has already sent SIGTERM to fseventsd runs to completion first: from that point it uses the non-interruptible sleep and runs its `launchctl` calls with the stop flag ignored, so it neither spins nor cuts its waits short. The whole post-SIGTERM part is bounded by one monotonic deadline of 50 s that includes its child calls (the relaunch polling stops at the deadline even if a `launchctl` call is slow), so it always finishes inside the plist's `ExitTimeOut` of 60 (launchd's default is "system-defined", `man launchd.plist`). A restart that has not yet sent SIGTERM is abandoned.
- **Single instance (C9).** The daemon takes an exclusive non-blocking `flock` at start on the file `lock` inside the directory `/var/run/fseventsd-watchdog/` (C13).
  - **Why a directory.** Any local user can hard-link a file they can reach by path, even one they cannot open. A lock file directly in `/var/run` could be linked from `/tmp` (same volume); it would then have a link count of 2, fail the check below, and every later start would run without the lock. Inside a directory of mode 0700 owned by root, no other user can reach the file, so no other user can link it.
  - **The directory.** macOS empties `/var/run` at every boot, so the daemon creates the directory itself: `mkdir` with mode **0700** (success or `EEXIST` both continue). It then opens it with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC` (a symlink or a non-directory there is refused) and `fstat`s that descriptor: it must be a directory, owned by uid 0, with no group or other permission bits.
  - **The file.** It is opened relative to the checked directory descriptor (`openat`), with `O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC` and mode **0600**, so only root can open it (on macOS `flock` grants an exclusive lock on a read-only descriptor, so a file any user can read would let any user hold the lock and keep the daemon from starting: AG4), and the descriptor is not inherited by child processes. The file name must be a plain name (no `/`, not `.` or `..`). After opening, `fstat` must show a regular file owned by uid 0, mode 0600 (no group or other bits) and a link count of 1.
  - **When a check fails.** Anything else is treated as not ours: the daemon logs an error and runs **without** the lock rather than exiting (exiting would let a planted file or directory disable it). It never `chmod`s, `chown`s or removes the directory or the file (a hard link to another root-owned file must not be modified), and creates nothing in a directory that failed its check. A copy started without root gets the "not running as root" reason (it may not create or open the directory).
  - The checks are pure functions over the `mkdir`, `open` and `fstat` results, unit-tested per the coverage pattern.
  - Another instance holds it (`EWOULDBLOCK`): log an error with the hint "the installed watchdog is already running; use --check to inspect it" and exit non-zero, so a manual `sudo fseventsd-watchdog` cannot run a second loop with its own cooldown (AG1).
  - Cannot open it for any other reason (e.g. `EACCES`: not running as root): log an error with the hint "not running as root; the lock is skipped" and continue without the lock. A non-root process cannot read fseventsd's footprint or signal it (F3), so it cannot restart anything. This is also the path the non-root daemon-loop integration test exercises.
- **Never exits on errors.** Every OS failure is logged and retried next tick. (launchd would restart it anyway, but a crash loop would hide the real error.)

### Logging

- launchd opens `/var/log/fseventsd-watchdog.log` via `StandardOutPath` and `StandardErrorPath`.
- One line per event: `2026-12-09T17:30:02Z INFO restart reason=warning pid=56148 ...` (UTC, RFC 3339, level, event, key=value; values containing spaces are double-quoted). Events come from a fixed vocabulary: `start`, `status`, `restart`, `restarted`, `skip`, `deferred`, `rate` (the >4-in-2h line, level WARN; renamed from `warn` so level and event do not overlap), `error`, `stop`. A restart attempt logs `restart` when SIGTERM is sent; this line is also what `--check` reads to find the last restart. Other key names are the builder's call.
- Error lines carry a one-line hint where one exists (e.g. EPERM → "the watchdog must run as root; reinstall with scripts/install.sh"; fseventsd missing → "launchd normally relaunches it within seconds; if this persists, reboot").
- Start-up line (version, config), hourly status line (`pid`, `footprint_mib`, `age`), every decision to act or not act, every error.

### Command line

- No arguments: run the daemon loop.
- `--check`: one-shot, read-only, never signals. Used by the installer after install and by the user for diagnosis. It runs every sub-check even when one fails, and prints one aligned line per sub-check, `name: value  [OK|FAIL]`, then a final `OK` or `PROBLEMS: <names>` line:
  - **watchdog job**: `launchctl print system/local.fseventsd-watchdog` → loaded, running PID, last exit status. FAIL if not loaded or not running (e.g. install failed, or the Background Items entry was turned off; the hint says where to turn it back on).
  - **watchdog log**: age of the newest line in `/var/log/fseventsd-watchdog.log`. FAIL if missing or older than 2 hours (the daemon writes an hourly status line).
  - **fseventsd**: PID, path check, age.
  - **footprint**: MiB, or the error (EPERM when not root: FAIL with hint "run with sudo").
  - **warning**: result of a `--last 10m` search.
  - **last restart**: time and reason of the newest `restart` line in the log, and the cooldown remaining derived from it, labelled "from log". `--check` holds no history of its own.
- `--check --verbose`: the same report, with detail lines under each sub-check: the raw `launchctl print` lines parsed, the identity checks, the footprint in bytes and as a fraction of the threshold, the full `log show` command, output and duration, the minimum-age state, and the log line the last restart was read from. All times are printed in UTC and labelled as such.
- Exit status for `--check`: 0 all sub-checks OK; 1 one or more FAIL; 2 usage error.
- `--version`; `--help` (usage, exit 0).
- Any other argument, or `--verbose` without `--check`: usage on stderr, exit 2, never enters the loop.
- Nothing else. The daemon has no verbose mode; its log already records every decision and an hourly status. No flags that change paths, thresholds or targets (AG4). Thresholds are constants.

### Install

- `scripts/install.sh`, run by the user from the repo: builds release **as the user** (`cargo build --release`), then uses `sudo` only for:
  - `launchctl bootout system /Library/LaunchDaemons/local.fseventsd-watchdog.plist` if loaded (by path: it returns after the job is gone);
  - install the binary to a temp name in `/usr/local/libexec` (root:wheel 0755) and `mv` it into place (new inode: overwriting a signed binary in place can get it killed);
  - install the plist (root:wheel 0644) and `launchctl bootstrap system <plist>`;
  - run `fseventsd-watchdog --check` as root and show the output; if it exits non-zero, install.sh says so and exits non-zero, leaving the daemon installed.
- install.sh uses `set -euo pipefail`, stops before any `sudo` if the build fails, echoes each step, refuses to install if `/usr/local/libexec` or `/Library/LaunchDaemons` (or a parent) is writable by anyone but root (a missing `/usr/local` or `/usr/local/libexec` is created by root, mode 0755, after its parents passed, and then checked), and ends with a summary (binary path, log path, how to run `--check`, how to uninstall). If `bootstrap` fails after `bootout`, it says plainly that the watchdog is not running.
- Further installer hardening (oxk.71, user "1A", 2026-12-11): install.sh runs `sudo -k` before the build, so no build code runs while a saved sudo password is live; it unsets `CARGO_BUILD_TARGET` and removes the previous build output before `cargo build`, and refuses to install if the build did not put a file at `target/release/fseventsd-watchdog` (so a stale binary is never installed); it refuses a source file (the built binary or the plist) that is a symlink or not a regular file, checked again right before root copies it; the "watchdog is NOT running" exit message also covers Control-C while waiting for the old job to stop; and the final error names the actual cause (a failed health check, or a passed one with no start line).
- `scripts/uninstall.sh`: idempotent; bootout if loaded, remove binary and plist (and the temporary names a failed install can leave). Before it stops or removes anything it applies the installer's root-only check to every folder above each file it found (`/`, `/usr`, `/usr/local`, `/usr/local/libexec`; `/`, `/Library`, `/Library/LaunchDaemons`) and stops, changing nothing, if one fails; a file that is absent is skipped without a check. It keeps the lock: it removes neither the lock file nor its directory `/var/run/fseventsd-watchdog/`, nor a lock file left at the old path `/var/run/fseventsd-watchdog.lock`. A hand-started copy is not a launchd job, so uninstall does not stop it and it keeps the lock file open; unlinking the file would let the next install lock a new file at the same path, and two watchdogs would run (AG1). `/var/run` is cleared at boot and an empty lock file does not block the next install. (`/var/run` is also `root:daemon` mode 775, so it fails the root-only check and root must not delete by path in it.) It leaves the log and prints its path, and says that the lock folder was kept.
- Plist `local.fseventsd-watchdog`: `ProgramArguments` = absolute binary path only; `RunAtLoad`; `KeepAlive` true; `ProcessType` **Interactive** (F7, AG3); `StandardOutPath`/`StandardErrorPath` the log file; `ExitTimeOut` 60. No `Nice`, no `LowPriorityIO`. (Same label as Hixie's script, deliberately: the two must not run together.)
- Expect a one-time "Background Items Added" notice from an unknown developer; turning that item off in System Settings → General → Login Items & Extensions stops the watchdog. The README says so.

### Testing

- Decision logic (`Watchdog`) tested with fakes for all five traits: every branch of both triggers, identity mismatches, minimum age, rate limit, counter reset, stale warnings, timeouts, relaunch success and failure, missing fseventsd, launchctl parse errors.
- Adapters tested against harmless real targets, as Hixie's tests do: rusage/path/start time on the test's own PID and a spawned `/bin/sleep`; signals on a spawned `sleep`; `launchctl` and `log` parsing via fake executables whose path is injected by the test (production passes the constants); the real `launchctl print system/com.apple.fseventsd` and a real `log show` once each, read-only.
- Timestamp tests: compact UTC timestamps parse correctly; a warning 1 s after process start is accepted, 1 s before is stale; the `<since>` window widens after a failed or late search. A line with the F1 path but the wrong PID is ignored.
- Child-runner tests with fake executables: normal output, non-zero exit, a fake that sleeps past a short test deadline (killed and reaped), a fake that writes more than the cap, a missing executable, and the stop flag interrupting a wait.
- `--check` report rendering is driven through the traits, so the root-only success output and every FAIL line are covered with fakes; exit codes 0, 1 and 2 are asserted.
- `main` stays a thin shim over `run(args, adapters) -> exit code`. Built-binary integration tests cover `--version`, `--help`, usage errors (exit 2), `--check` as a normal user (EPERM path, exit 1), and the daemon loop started then stopped with SIGTERM (exit 0, within a second thanks to the sliced sleep).
- **Coverage pattern for 100% regions (no exclusions of production code; test-only code is not measured, C12).** Each OS adapter is split in two: a branch-free `unsafe` shim that makes the syscall and returns the raw result (`rc`, `errno`, buffer), and a pure `map(rc, errno, buf) -> Result<..>` function holding every branch. The shim is covered by the real-system tests; `map` is covered by unit tests with injected values, so OS errors that cannot be provoked on demand are still tested. Failures that cannot happen in practice use non-branching forms (compare path bytes rather than `from_utf8`; `expect` only for true invariants, with the invariant in the message). Writes to the log (stdout/stderr) ignore errors with `let _ =`, since there is nowhere to report them. The stop flag is passed into the loop and the child runner (an `Arc<AtomicBool>` or `&AtomicBool`), never read from a global, so tests set it directly; only `main` wires it to the SIGTERM handler.
- **OS contract tests (C10).** Every assumption about an OS command's input or output format is stated in this doc as a contract and proven by a test that runs the real command, on this Mac and on CI's `macos-latest` (asserting shape, not this Mac's values):
  - `launchctl print system/com.apple.fseventsd` yields a PID that the parser extracts from the top-level `pid = N` line, and that PID's `exe_path` is F1.
  - The time window: write a probe with `/usr/bin/logger`, then run the production search code path (with the predicate swapped for `process == "logger" AND eventMessage == "<probe>"`, F12) with `<since>` computed by the production code from the wall clock; the probe is found, and its parsed timestamp is within a few seconds of the wall clock. This catches a wrong offset or a wrong precision.
  - The production predicate runs against the real log without error (zero or more records), proving the predicate syntax.
  - Record parsing: every line of a real `log show --style compact --timezone UTC` sample either parses as a header-anchored record or is one of the known non-record lines.
- Built-binary tests that spawn the daemon pass `LLVM_PROFILE_FILE` through (the test harness does not `env_clear` them) so coverage is collected, wait for the `start` log line before sending SIGTERM, and are killed via their own process group if they overrun. The child runner puts each child in its own process group and kills the group on timeout, so a `log` child cannot outlive its deadline.
- **Definition of Done.** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and the `.coverage-thresholds.json` command (100% lines, functions, regions) pass locally and on CI; every OS contract test above passes on this Mac and on CI; `scripts/install.sh` and `scripts/uninstall.sh` pass `bash -n` and are reviewed (not run by the agent); the README covers install from a real terminal (F13), `--check`, the Background Items notice, and uninstall. Acceptance after the user installs: `sudo fseventsd-watchdog --check` prints `OK`.
- Safety: integration tests that run the real daemon loop or `--check` refuse to run when `euid == 0` (they fail with a message), so a test can never signal the real fseventsd. No test sends a signal to anything but a process the test spawned.

## Assumptions

### Confirmed

- C1. Two triggers: log warning and size backup. — brief, "user chose 1 A"
- C2. Separate repo at `~/Developer/fseventsd-watchdog`, Rust. — brief, "2 A", "3 A"
- C3. 100% coverage of lines, functions and regions with `cargo llvm-cov`. — user: "1B" (to the coverage question)
- C4. Trigger 1 polls the stored log instead of streaming it. — user: "1A" (to "how should the watchdog look for the warning line")
- C5. Log file only now; a per-user notifier later as separate work. — user: "2C"
- C7. One 15-minute cooldown shared by both triggers; warnings during it are deferred, not dropped; loud log line above 4 restarts in 2 hours. — user: "3A"
- C8. No daemon verbose flag; `--check --verbose` for on-demand debugging. — user: "A" (to decision 4, verbose output)
- C6. Root can read fseventsd's footprint with `proc_pid_rusage`. — user's sudo probe output (F3)
- C9. Keep the single-instance lock; if it cannot be opened because the process is not root, log an error with a hint and carry on (a non-root copy cannot read or signal fseventsd). — user: "1A" (round-2 clarification, Question 1)
- C11. Keep the lock and make it root-only (0600, checked after opening), resolving the round-1 disagreement between the security and architect reviewers. — user: "1A" (design review escalation, occurrence 2, Decision 1)
- C12. The 100% coverage rule applies to production code; test-only code (unit-test modules, fakes, test helpers) is not measured. — user: "1B no need to cover tests of tests. we should exclude test coverage of tests" (plan review clarification, 2026-12-11)
- C13. Lock lives in root-owned 0700 /var/run/fseventsd-watchdog/, created by the daemon. Confirmed by the user 2026-12-11: "2A"
- C14. Fix the five installer-hardening findings (oxk.71) now, not as follow-ups. — user: "1A" (2026-12-11)
- C10. The design states OS-format details as contracts, and each is proven by a test that runs the real command (here and on CI), rather than relying on details pinned on paper. — user: "2A" (round-2 clarification, Question 2)

### Confirmed agent proposals

- C-A1. Threshold 1 GiB, two consecutive readings, 60 s sampling. — brief "Proposed"; research found nothing against (healthy max estimated ~100 MB from Hixie's record figures). Confirmed by the user: "all approved" (2026-12-10).
- C-A2. Poll interval 2 min with a 5 min window; startup search back to boot. Confirmed by the user: "all approved" (2026-12-10). (Narrowed in occurrence 2 round 1 to the current fseventsd's start time, which covers the same warnings: only the current process's warnings count.)
- C-A3. Restart sequence SIGTERM → 10 s → SIGKILL → confirm new PID within 30 s. — brief "Proposed" Confirmed by the user: "all approved" (2026-12-10). Refined 2026-12-11: the relaunch wait is bounded by the 50 s post-SIGTERM budget instead of a separate 30 s; user answer "A" (oxk.64).
- C-A4. Minimum age 60 s before any restart. Confirmed by the user: "all approved" (2026-12-10).
- C-A5. `ProcessType = Interactive`. Confirmed by the user: "all approved" (2026-12-10).
- C-A6. Install paths `/usr/local/libexec/fseventsd-watchdog`, `/Library/LaunchDaemons/local.fseventsd-watchdog.plist`, `/var/log/fseventsd-watchdog.log`; no rotation. Confirmed by the user: "all approved" (2026-12-10).
- C-A7. `--check` mode; hourly status line. Confirmed by the user: "all approved" (2026-12-10).
- C-A9. One logged-in user; the user is the only operator. Confirmed by the user: "all approved" (2026-12-10).

### Unconfirmed

- A8. (Fact, not a decision; cannot be confirmed by approval.) The warning line stays in the stored log for at least one poll window under heavy load. F4 says ~6 h on a light day. Mitigation if wrong: the size trigger is the backstop.

## Builder's calls (settled during the builder check)

- Start time comes from `proc_pidinfo` `PROC_PIDTBSDINFO` (wall clock, seconds + microseconds) for both identity and log comparison; `ri_proc_start_abstime` (Mach ticks, pauses during sleep) is not used.
- The daemon loop exits cleanly (status 0) on SIGTERM (see Stopping), so `main`'s loop is coverable by an integration test without extra flags.
- Tests that touch the real `launchctl`/`log` must pass on GitHub's `macos-latest` runner (a different machine): assert on shape, not on values from this Mac.
- Rate-limit and restart history are kept in memory only; a watchdog restart resets them. (`--check` derives the last restart from the log file instead.)

## Left to the builder

Module layout, trait and type names, error types, log key names, how fakes are built, the
exact parsing code (within F5), and the work-unit split.

## Revision history

- Round 1 of the design review gate (2026-12-10): added `--timezone UTC` and header-anchored parsing; a shared child runner with deadlines for every command (launchctl 10 s); `--check` checks the watchdog's own job and log, reads the last restart from the log, and has exit codes 0/1/2; search window runs from the last successful search (still at least 5 minutes, refining C-A2); monotonic vs wall clock; interruptible sleep; single-instance lock; usage errors; installer hardening; test-safety guard. Remaining minor follow-ups are BEADS tasks under the epic.

- Round 2 (2026-12-11): Clarify signal C3 (four blockers induced by the round-1 fixes). The user answered "1A 2A". Fixed: `--start` carries `+0000` (F11); millisecond timestamps; lock falls back for non-root (C9); OS contract tests (C10); coverage pattern (shim + pure `map`), injected stop flag, process groups, readiness wait, Definition of Done. Added F9–F13 from the live incident of 2026-12-11. New gate occurrence starts at round 1.

- Occurrence 2, round 1 (2026-12-11): 5 of 6 approved; Security rated the 0644 lock file a blocker and Architect rated the same issue minor, so the rule escalated (disputed). The user chose "1A" (revise). Fixed: lock created 0600 with `O_RDWR|O_NOFOLLOW|O_CLOEXEC` plus an `fstat` check (C11); the restart sequence ignores the stop flag after SIGTERM, with a 50 s overall deadline inside `ExitTimeOut`; the startup search runs from the current fseventsd's start, never blocks the normal poll, and retries at most every 10 minutes; `Since` window variant; hitting the output cap is an error.

- Occurrence 2, round 2 (2026-12-11): all six approved (PASS). Folded in from minors: normal-poll window never earlier than the current fseventsd's start; lock check requires mode 0600 and link count 1 and never `chmod`s. Remaining minors are BEADS follow-ups under the epic.
- Execution (2026-12-11): relaunch wait bounded by the 50 s post-SIGTERM budget; unused RELAUNCH_WAIT removed (user "A", oxk.64).
- Plan review (2026-12-11): repeated identical errors are logged once and then counted in the hourly status line (oxk.35), which refines "every error" in Logging/G4; install.sh also refuses when run as root or without a terminal (F13, oxk.19); a pending warning stays pending until SIGTERM is sent or the target changes. `--check` prints one `searching the log (up to 60 s)...` progress line before the search (oxk.29).
- WU-14 (2026-12-11), user answer "1A 2A": (1) installer hardening (oxk.71): `changing=1` is set before the bootout so Control-C during the wait still reports whether a watchdog is running; `sudo -k` before the build; `CARGO_BUILD_TARGET` unset and the previous build output removed before the build, with a refusal when the build leaves no file at the expected path; symlinked or non-regular source files refused right before the root copy; the final error message matches its cause (C14). (2) The lock moved from the file `/var/run/fseventsd-watchdog.lock` to the file `lock` inside the root-owned 0700 directory `/var/run/fseventsd-watchdog/`, which the daemon creates at start and checks through an open descriptor; this stops another user from hard-linking the lock file to force lock-less starts (oxk.63, C13). `Config.lock_path` became `lock_dir` + `lock_name`; uninstall.sh removes the file, then the directory with `rmdir`.
- WU-16 (2026-12-11), CodeRabbit review of PR #2: uninstall keeps the lock (cleared at boot), avoiding a lock split with a hand-started copy (CodeRabbit, orchestrator decision). Also: uninstall applies the installer's root-only folder check before it stops or removes anything, and no longer removes the old-path lock file (`/var/run` fails that check); the installer creates a missing `/usr/local` as root (0755) after `/` and `/usr` pass the check, then checks it; the size trigger acts only on a tick with a successful reading over the threshold (failed reads keep the count, user answer "A"); a SIGTERM that could not be sent leaves the warning pending (C7) while still starting the cooldown; during the SIGTERM wait an unreadable start time is not taken for an exit (the full identity check still gates SIGKILL); a new instance that reuses the old pid is recognised by its start time; `--check --verbose` fails when its identity check fails; the SIGTERM handler is installed in daemon mode only; a reader thread that cannot be started kills and reaps the child and returns an error.

## Follow-ups (not in this project)

- Per-user notifier (LaunchAgent that watches the log file and posts a notification). — user "2C"
- Optional live `log stream` source behind the same trait, if 2-minute delay ever matters.
- Log rotation via `/etc/newsyslog.d`, if the log grows.
