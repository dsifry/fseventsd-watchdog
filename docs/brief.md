# fseventsd-watchdog: brief

Written 2026-12-09 from a research session. This is the starting spec for
`/start-task`. Decisions marked **Decided** were made by the user; everything
else is a proposal to be confirmed in brainstorming.

## Problem

On this Mac (Mac Studio, Apple silicon, 36 GB, macOS 26.6.2 build 25G83),
`fseventsd` grew to 37 GB, almost all of it compressed or swapped (resident
~78 MB). Swap filled (38.7 of 39.9 GB), load reached ~450 on 14 cores and the
machine stalled. The trigger was heavy file churn: git worktrees, the Go build
cache and parallel `go test`/pytest runs on an external APFS volume. A normal
fseventsd uses about 4 MB. Restarting it (`sudo killall fseventsd`) frees the
memory at once; launchd starts a fresh one.

## What is known (sources)

- Apple Developer Forums, thread 849819, "fseventsd cleanup cursor exhaustion
  and notification stalls" (Oct 2026; FB25090184, FB25224901, FB25346707).
  An Apple DTS engineer: "there are definitely bugs here". No fix shipped.
  https://developer.apple.com/forums/thread/849819
- Hixie's analysis and watchdog (read in full; the model for trigger 1):
  https://github.com/Hixie/contraptions/tree/main/fseventsd-watchdog
  - A 32-bit sweeper cursor in fseventsd 1413.160.2 (macOS 26.6.2) wraps at
    0xFFFFFE00 after ~8.4 M passes; records are then never freed.
  - The permanent leak can only start after fseventsd logs
    `event table has grown too large. (filled 196608 / mask 0x3ffff)`, once
    per process. Restarting at that message prevents the leak.
  - His script: `log stream --style compact --predicate 'processImagePath ==
    "<fseventsd path>" AND eventMessage BEGINSWITH "event table has grown too
    large"'`; takes the PID from the line header; acts only if it equals the
    `pid = N` from `launchctl print system/com.apple.fseventsd`; SIGTERM. On
    `=== Messages dropped` it runs `log show --last 10m`; at start it runs
    `log show --last boot` alongside the stream. Exits non-zero if the stream
    ends (launchd restarts it); exits 0 if fseventsd is missing.
- kosmos #7860 (description only; code is in a private repo): size-based
  watchdog, root LaunchDaemon every 300 s, reads top's MEM (includes
  compressed pages), restarts above 2 GiB at most once an hour, sooner above
  8 GiB but never within 15 min, verifies a new fseventsd appears.
  https://github.com/joshualeestone/kosmos/issues/7860
- talkstream/fseventsd-runaway: a runaway that the cursor theory does not
  explain; `launchctl kickstart -k system/com.apple.fseventsd` fails under SIP
  (error 150); `kill -TERM` works, once needed SIGKILL after 10 s;
  `.fseventsd/no_log` did not help. https://github.com/talkstream/fseventsd-runaway
- fseventsd's jetsam soft limit is 30 MB (`launchctl print
  system/com.apple.fseventsd`), but it is not enforced in practice.
- The stored system log on this Mac kept less than a day of fseventsd's
  messages, so a single missed log line cannot be recovered later.

Cost of a restart: fseventsd's event history is lost, so Time Machine does a
deep scan on its next backup and file watchers may rescan once. Spotlight kept
indexing after restarts in two reports.

## Decided

1. **Two triggers** (user chose 1 A):
   - **Trigger 1, early warning:** watch the log for the "event table has
     grown too large" message from the running fseventsd and restart it, as
     Hixie's script does (stream + catch-up on dropped messages + search back
     to boot at start).
   - **Trigger 2, size backup:** restart fseventsd when its memory footprint
     passes a threshold, to catch runaways that do not log the warning.
2. **New repo** at `~/Developer/fseventsd-watchdog` (user chose 2 A).
3. **Rust** (user chose 3 A). The user is new to Rust and wants this to be a
   test of how metaswarm handles a Rust project (its TDD, coverage gate and
   reviews).

## Proposed (confirm in brainstorming)

- Size reading: `proc_pid_rusage(pid, RUSAGE_INFO_V4)` → `ri_phys_footprint`,
  which counts compressed memory, instead of parsing `top`. Note: resident
  size (RSS) is the wrong signal — it was 78 MB during a 37 GB leak.
- Threshold 1 GiB; two readings in a row over it; sample every 60 s.
- Restart: SIGTERM, wait up to 10 s, SIGKILL if still alive, then confirm a
  new PID from launchctl. At most one size-triggered restart per 15 min.
- Before signalling, re-check that the PID is still the launchd-managed
  fseventsd (PID from `launchctl print`, executable path matches).
- Dependencies: only `libc`; no other crates in the root-run binary.
- Install: binary in a root-owned directory (e.g. `/usr/local/libexec`,
  root:wheel 755), root LaunchDaemon plist, log to
  `/var/log/fseventsd-watchdog.log`. Installing needs the user's sudo; the
  agent writes the installer but never runs it.
- Testing: all OS access behind traits (process info, signals, launchctl, log
  stream) so the decision logic is tested with fakes; 100% coverage with
  `cargo llvm-cov` (not yet installed).

## Out of scope

- Fixing the Docker Desktop VM memory (separate: switch to Docker VMM).
- `.fseventsd/no_log`, Spotlight exclusions: research found them weak.
