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

One binary, one thread, one loop. A `Watchdog` struct holds state and depends on five traits;
`main` builds it from the real adapters with compile-time constant paths.

```
main ──► Watchdog<P: Procs, S: Signals, L: Launchd, G: LogSearch, C: Clock>
           tick() every 60 s:
             1. fseventsd = launchd.current_pid()          (None / parse error → log, skip)
             2. size check   (every tick)
             3. warning check (every 2nd tick; at startup: search back to boot)
             4. hourly status line
```

Traits (names are the builder's call; responsibilities are fixed):

- **Launchd**: current fseventsd PID from `launchctl print system/com.apple.fseventsd` → `Ok(Some(pid))`, `Ok(None)` (not running), `Err` (unparseable / command failed / timed out). Also, for `--check`, the watchdog's own job state from `launchctl print system/local.fseventsd-watchdog` (loaded or not, pid, last exit status).
- **Procs**: for a PID, one snapshot call returning `footprint_bytes` (`ri_phys_footprint`), `start` (wall-clock start, seconds + microseconds, from `proc_pidinfo` `PROC_PIDTBSDINFO` `pbi_start_tvsec`/`pbi_start_tvusec`), `exe_path` (`proc_pidpath`); plus `is_alive`. The same `start` value serves both identity and the comparison with log timestamps.
- **Signals**: send SIGTERM / SIGKILL to a PID.
- **LogSearch**: run `log show` for a window (`Last(Duration)` or `Boot`) and return the warning matches as `(pid, timestamp)`; also reports errors and timeouts.
- **Clock**: `monotonic_now` (cooldown, timeouts, tick scheduling, the 2-hour restart count), `wall_now` (UTC; process age, log windows), and `sleep`. The real sleep runs in slices of at most 250 ms and returns early when the stop flag (set by the SIGTERM handler) is set. Tests use a fake clock; no test sleeps for real except the adapter tests.

**Child processes.** Every external command (`launchctl`, `log`) runs through one shared runner: absolute path, argv (never a shell), `env_clear()` plus a fixed minimal environment, stdout/stderr read concurrently with the wait (so a full pipe cannot stall it) and capped at 1 MiB each, a deadline after which the child is killed and reaped, and the stop flag checked while waiting. Deadlines: `launchctl print` 10 s; `log show` 60 s; boot search 120 s. A timeout is an error like any other: logged, retried next tick. Paths and deadlines come from one config struct with a `const` production value; tests construct their own (fake executables, short deadlines). Nothing in the environment or argv can reach that struct (AG4).

### Process identity

A target is `(pid, start_time)`, never a bare PID. Before any signal, re-read: launchd PID == target
pid, `exe_path` == F1 path, `start_time` == recorded start time. Any mismatch → log "not signalling"
with the reason, take no action. This closes PID reuse and the launchctl-to-kill gap (AG2), except for an accepted residual: macOS has no pidfd, so a microsecond window remains between the last check and `kill(2)`; exploiting it needs a root process's PID to be reused inside that window, which a non-root user cannot arrange.

### Trigger 1: warning

- Every 2 minutes: `log show --style compact --timezone UTC --start '<since>' --predicate 'processImagePath == "<F1 path>" AND eventMessage BEGINSWITH "event table has grown too large"'`, where `<since>` is the wall-clock time of the last **successful** search minus 1 minute of overlap, and never less than 5 minutes back. So a delayed poll, a timed-out search or a long sleep widens the next window instead of leaving a gap.
- At startup, and after any failed boot search: the same search with `--last boot` (deadline 120 s), so a warning logged while the watchdog was down is not missed. Until a boot search succeeds, each poll retries it.
- **Timestamps are UTC.** `--timezone UTC` is mandatory: without it `log show` prints local time with no offset, in the timezone in force when the entry was written (`man log`), and the comparison below would silently discard real warnings. The compact timestamp `YYYY-MM-DD HH:MM:SS.ffffff` is parsed as UTC (days-from-civil arithmetic; no crate needed).
- **Parsing.** Only lines that fully match the compact record header (`<timestamp> <type> fseventsd[<pid>:<tid>] ...`) are records; the PID is taken from that header, never from message text. Other lines (the `Filtering the log data using ...` line, the column header, continuation lines) are ignored.
- A match counts only if its PID is the **current** fseventsd and its timestamp is not before that process's start, compared at one-second precision (start truncated to the second) so a warning logged in the first second is accepted. Stale lines from an old process are logged and ignored.
- Act once per target: remember the last target restarted for a warning.
- Subject to the shared cooldown below. A warning that arrives during the cooldown is remembered (as its target) and acted on when the cooldown ends, if that target is still the current fseventsd; otherwise it is dropped with a log line.
- `log show` timeouts and failures go through the shared runner (above); the next poll's window covers the gap.

### Trigger 2: size

- Every 60 s read `ri_phys_footprint`. Not RSS: RSS was 78 MB during the 37 GB leak.
- Restart after **two consecutive readings > 1 GiB for the same target**; the counter resets when the target changes or a reading is ≤ 1 GiB.
- Subject to the shared cooldown below. While suppressed, log each over-threshold reading once per tick; act on the first qualifying tick after the cooldown ends.
- `proc_pid_rusage` error → log it; if it fails at startup with EPERM, log loudly that the watchdog is not running as root.

### Safety rails (both triggers)

- **Shared cooldown**: no restart, from either trigger, within 15 minutes of the previous restart attempt (measured from when the previous SIGTERM was sent, successful or not). Worst case: 4 restarts an hour. If more than 4 restarts happen within any 2 hours, log a `WARN` line saying so (fseventsd is being restarted unusually often; look at the workload).
- **Minimum age**: never signal an fseventsd younger than 60 s (well above launchd's 10 s minimum runtime; guards AG1).
- **Restart sequence**: identity check → SIGTERM → poll every 250 ms up to 10 s for exit (alive check uses identity, not bare PID) → if still alive, identity check → SIGKILL → wait up to 5 s → poll launchctl once a second, up to 30 s, for a **new** PID. Log the outcome: new PID and time to relaunch, or an error that fseventsd has not come back (the watchdog cannot start it: `kickstart -k` fails under SIP).
- **Stopping.** SIGTERM sets a stop flag (the handler only stores to an atomic). The loop, sleeps and child waits check it and the daemon exits with status 0 within about a second. A restart sequence that has already sent SIGTERM to fseventsd runs to completion first (at most ~45 s), so the plist sets `ExitTimeOut` to 60 (launchd's default is "system-defined", `man launchd.plist`). A restart that has not yet sent SIGTERM is abandoned.
- **Single instance.** The daemon takes an exclusive `flock` on `/var/run/fseventsd-watchdog.lock` (root-owned) at start and exits with an error if another instance holds it, so a manual `sudo fseventsd-watchdog` cannot run a second loop with its own cooldown (AG1).
- **Never exits on errors.** Every OS failure is logged and retried next tick. (launchd would restart it anyway, but a crash loop would hide the real error.)

### Logging

- launchd opens `/var/log/fseventsd-watchdog.log` via `StandardOutPath` and `StandardErrorPath`.
- One line per event: `2026-12-09T17:30:02Z INFO restart reason=warning pid=56148 ...` (UTC, RFC 3339, level, event, key=value; values containing spaces are double-quoted). Events come from a fixed vocabulary: `start`, `status`, `restart`, `restarted`, `skip`, `deferred`, `warn`, `error`, `stop`. A restart attempt logs `restart` when SIGTERM is sent; this line is also what `--check` reads to find the last restart. Other key names are the builder's call.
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
- install.sh uses `set -euo pipefail`, stops before any `sudo` if the build fails, echoes each step, refuses to install if `/usr/local/libexec` or `/Library/LaunchDaemons` (or a parent) is writable by anyone but root, and ends with a summary (binary path, log path, how to run `--check`, how to uninstall). If `bootstrap` fails after `bootout`, it says plainly that the watchdog is not running.
- `scripts/uninstall.sh`: idempotent; bootout if loaded, remove binary, plist and lock file, leave the log and print its path.
- Plist `local.fseventsd-watchdog`: `ProgramArguments` = absolute binary path only; `RunAtLoad`; `KeepAlive` true; `ProcessType` **Interactive** (F7, AG3); `StandardOutPath`/`StandardErrorPath` the log file; `ExitTimeOut` 60. No `Nice`, no `LowPriorityIO`. (Same label as Hixie's script, deliberately: the two must not run together.)
- Expect a one-time "Background Items Added" notice from an unknown developer; turning that item off in System Settings → General → Login Items & Extensions stops the watchdog. The README says so.

### Testing

- Decision logic (`Watchdog`) tested with fakes for all five traits: every branch of both triggers, identity mismatches, minimum age, rate limit, counter reset, stale warnings, timeouts, relaunch success and failure, missing fseventsd, launchctl parse errors.
- Adapters tested against harmless real targets, as Hixie's tests do: rusage/path/start time on the test's own PID and a spawned `/bin/sleep`; signals on a spawned `sleep`; `launchctl` and `log` parsing via fake executables whose path is injected by the test (production passes the constants); the real `launchctl print system/com.apple.fseventsd` and a real `log show` once each, read-only.
- Timestamp tests: compact UTC timestamps parse correctly; a warning 1 s after process start is accepted, 1 s before is stale; the `<since>` window widens after a failed or late search. A line with the F1 path but the wrong PID is ignored.
- Child-runner tests with fake executables: normal output, non-zero exit, a fake that sleeps past a short test deadline (killed and reaped), a fake that writes more than the cap, a missing executable, and the stop flag interrupting a wait.
- `--check` report rendering is driven through the traits, so the root-only success output and every FAIL line are covered with fakes; exit codes 0, 1 and 2 are asserted.
- `main` stays a thin shim over `run(args, adapters) -> exit code`. Built-binary integration tests cover `--version`, `--help`, usage errors (exit 2), `--check` as a normal user (EPERM path, exit 1), and the daemon loop started then stopped with SIGTERM (exit 0, within a second thanks to the sliced sleep).
- Coverage patterns for 100% regions: no conversions that cannot fail in practice (compare path bytes rather than `from_utf8`); each `?` path gets a test that reaches it; no coverage exclusions.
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

### Confirmed agent proposals

- C-A1. Threshold 1 GiB, two consecutive readings, 60 s sampling. — brief "Proposed"; research found nothing against (healthy max estimated ~100 MB from Hixie's record figures). Confirmed by the user: "all approved" (2026-12-10).
- C-A2. Poll interval 2 min with a 5 min window; startup search back to boot. Confirmed by the user: "all approved" (2026-12-10).
- C-A3. Restart sequence SIGTERM → 10 s → SIGKILL → confirm new PID within 30 s. — brief "Proposed" Confirmed by the user: "all approved" (2026-12-10).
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

## Follow-ups (not in this project)

- Per-user notifier (LaunchAgent that watches the log file and posts a notification). — user "2C"
- Optional live `log stream` source behind the same trait, if 2-minute delay ever matters.
- Log rotation via `/etc/newsyslog.d`, if the log grows.
