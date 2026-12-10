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
  `PROC_PIDPATHINFO_MAXSIZE`, `kill`. No hand-written `extern` blocks. (`proc_pid_rusage` takes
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

- **Launchd**: current fseventsd PID from `launchctl print system/com.apple.fseventsd` → `Ok(Some(pid))`, `Ok(None)` (not running), `Err` (unparseable / command failed).
- **Procs**: for a PID, `footprint_bytes`, `start_time` (`ri_proc_start_abstime`), `exe_path` (`proc_pidpath`), `is_alive`.
- **Signals**: send SIGTERM / SIGKILL to a PID.
- **LogSearch**: run `log show` for a window (`Last(Duration)` or `Boot`) and return the warning matches as `(pid, timestamp)`; also reports errors and timeouts.
- **Clock**: now, sleep. Tests use a fake clock; no test sleeps for real except the adapter tests.

### Process identity

A target is `(pid, start_time)`, never a bare PID. Before any signal, re-read: launchd PID == target
pid, `exe_path` == F1 path, `start_time` == recorded start time. Any mismatch → log "not signalling"
with the reason, take no action. This closes PID reuse and the launchctl-to-kill gap (AG2).

### Trigger 1: warning

- Every 2 minutes: `log show --style compact --last 5m --predicate 'processImagePath == "<F1 path>" AND eventMessage BEGINSWITH "event table has grown too large"'`. The 5-minute window over a 2-minute interval tolerates a late poll.
- At startup: the same search with `--last boot`, so a warning logged while the watchdog was down is not missed.
- A match counts only if its PID is the **current** fseventsd and its timestamp is not before that process's start (stale lines from an old process are logged and ignored).
- Act once per target: remember the last target restarted for a warning.
- Subject to the shared cooldown below. A warning that arrives during the cooldown is remembered (as its target) and acted on when the cooldown ends, if that target is still the current fseventsd; otherwise it is dropped with a log line.
- `log show` gets a timeout (60 s; boot search 120 s). On timeout, kill the child, log, try again next poll.

### Trigger 2: size

- Every 60 s read `ri_phys_footprint`. Not RSS: RSS was 78 MB during the 37 GB leak.
- Restart after **two consecutive readings > 1 GiB for the same target**; the counter resets when the target changes or a reading is ≤ 1 GiB.
- Subject to the shared cooldown below. While suppressed, log each over-threshold reading once per tick; act on the first qualifying tick after the cooldown ends.
- `proc_pid_rusage` error → log it; if it fails at startup with EPERM, log loudly that the watchdog is not running as root.

### Safety rails (both triggers)

- **Shared cooldown**: no restart, from either trigger, within 15 minutes of the previous restart attempt (measured from when the previous SIGTERM was sent, successful or not). Worst case: 4 restarts an hour. If more than 4 restarts happen within any 2 hours, log a `WARN` line saying so (fseventsd is being restarted unusually often; look at the workload).
- **Minimum age**: never signal an fseventsd younger than 60 s (well above launchd's 10 s minimum runtime; guards AG1).
- **Restart sequence**: identity check → SIGTERM → poll every 250 ms up to 10 s for exit (alive check uses identity, not bare PID) → if still alive, identity check → SIGKILL → wait up to 5 s → poll launchctl up to 30 s for a **new** PID. Log the outcome: new PID and time to relaunch, or an error that fseventsd has not come back (the watchdog cannot start it: `kickstart -k` fails under SIP).
- **Never exits on errors.** Every OS failure is logged and retried next tick. (launchd would restart it anyway, but a crash loop would hide the real error.)

### Logging

- launchd opens `/var/log/fseventsd-watchdog.log` via `StandardOutPath` and `StandardErrorPath`.
- One line per event: `2026-12-09T17:30:02Z INFO restart reason=warning pid=56148 ...` (UTC, RFC 3339, level, key=value). Exact keys are the builder's call.
- Start-up line (version, config), hourly status line (`pid`, `footprint_mib`, `age`), every decision to act or not act, every error.

### Command line

- No arguments: run the daemon loop.
- `--check`: one-shot, read-only. Prints the fseventsd PID, path check, age, footprint (or the error, e.g. EPERM when not root), and the result of a `--last 10m` warning search. Used by the installer after install and by the user for diagnosis. Never signals.
- `--check --verbose`: the same one-shot check, showing its working: the raw `launchctl print` line it parsed, the path and start-time identity checks, the footprint in bytes and as a fraction of the threshold, the full `log show` command, output and duration, and whether a restart would be allowed now (cooldown remaining, minimum age). Still read-only. `--verbose` is accepted only together with `--check`.
- `--version`.
- Nothing else. The daemon has no verbose mode; its log already records every decision and an hourly status. No flags that change paths, thresholds or targets (AG4). Thresholds are constants.

### Install

- `scripts/install.sh`, run by the user from the repo: builds release **as the user** (`cargo build --release`), then uses `sudo` only for:
  - `launchctl bootout system /Library/LaunchDaemons/local.fseventsd-watchdog.plist` if loaded (by path: it returns after the job is gone);
  - install the binary to a temp name in `/usr/local/libexec` (root:wheel 0755) and `mv` it into place (new inode: overwriting a signed binary in place can get it killed);
  - install the plist (root:wheel 0644) and `launchctl bootstrap system <plist>`;
  - run `fseventsd-watchdog --check` as root and show the output.
- `scripts/uninstall.sh`: bootout, remove binary and plist, leave the log.
- Plist `local.fseventsd-watchdog`: `ProgramArguments` = absolute binary path only; `RunAtLoad`; `KeepAlive` true; `ProcessType` **Interactive** (F7, AG3); `StandardOutPath`/`StandardErrorPath` the log file. No `Nice`, no `LowPriorityIO`. (Same label as Hixie's script, deliberately: the two must not run together.)
- Expect a one-time "Background Items Added" notice from an unknown developer; turning that item off in System Settings → General → Login Items & Extensions stops the watchdog. The README says so.

### Testing

- Decision logic (`Watchdog`) tested with fakes for all five traits: every branch of both triggers, identity mismatches, minimum age, rate limit, counter reset, stale warnings, timeouts, relaunch success and failure, missing fseventsd, launchctl parse errors.
- Adapters tested against harmless real targets, as Hixie's tests do: rusage/path/start time on the test's own PID and a spawned `/bin/sleep`; signals on a spawned `sleep`; `launchctl` and `log` parsing via fake executables whose path is injected by the test (production passes the constants); the real `launchctl print system/com.apple.fseventsd` and a real `log show` once each, read-only.
- `main`/`--check` covered by an integration test that runs the built binary with `--check` as a normal user (expects the EPERM path) and `--version`.
- No test sends a signal to anything but a process the test spawned.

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

- `ri_proc_start_abstime` is Mach ticks (pauses during sleep): use it only for identity; take the wall-clock start time (e.g. `proc_pidinfo` `PROC_PIDTBSDINFO` start seconds) for comparing against log timestamps.
- The daemon loop exits cleanly (status 0) on SIGTERM via a libc signal handler setting a flag, so `main`'s loop is coverable by an integration test without extra flags.
- Tests that touch the real `launchctl`/`log` must pass on GitHub's `macos-latest` runner (a different machine): assert on shape, not on values from this Mac.
- Rate-limit and restart history are kept in memory only; a watchdog restart resets them.

## Left to the builder

Module layout, trait and type names, error types, log key names, how fakes are built, the
exact parsing code (within F5), and the work-unit split.

## Follow-ups (not in this project)

- Per-user notifier (LaunchAgent that watches the log file and posts a notification). — user "2C"
- Optional live `log stream` source behind the same trait, if 2-minute delay ever matters.
- Log rotation via `/etc/newsyslog.d`, if the log grows.
