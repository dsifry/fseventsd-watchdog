# fseventsd-watchdog

A small background program for macOS that restarts `fseventsd` before a
memory leak in it can stall your Mac.

## What it does and why

`fseventsd` is the macOS service that tells apps when files change.
Spotlight, Time Machine, editors and build tools all rely on it. It
normally uses a few megabytes of memory.

On some Macs it has a bug: it logs the message
`event table has grown too large`, and from then on its memory grows
without limit. On the Mac this was written for it reached 37 GB, filled
the swap space and made the machine unusable. Apple knows about the bug
and has not shipped a fix. Restarting `fseventsd` frees the memory at
once, and macOS starts a fresh copy within seconds.

The watchdog does that restart for you. It checks once a minute and
restarts `fseventsd` in two cases:

1. **The warning.** `fseventsd` logged `event table has grown too large`.
   The watchdog looks for this every two minutes.
2. **The size.** `fseventsd` is using more than 1 GiB of memory on two
   checks in a row. This is the backup, for a leak that starts without
   the warning.

It is careful about it:

- It only ever signals the `fseventsd` that macOS itself is running,
  and checks that it is the same process right before each signal.
- It waits at least 15 minutes between restarts, and never restarts an
  `fseventsd` that is less than a minute old.
- It writes every decision, and every reason for not acting, to a log
  file.

It runs as root, because only root can read `fseventsd`'s memory use
and restart it. It has no settings and no network access.

## What you need

- A Mac. It was built and tested on Apple silicon with macOS 26.
- Rust, to build it. If `cargo --version` does not work in Terminal,
  install Rust from <https://rustup.rs> and open a new Terminal window.
- An administrator account, because installing needs `sudo`.

## Install

Open the **Terminal** app, go to this folder and run the installer:

```sh
cd ~/Developer/fseventsd-watchdog
./scripts/install.sh
```

Run it yourself, in Terminal, not through an AI agent or another tool
that runs commands for you. The installer asks for your password with
`sudo`, and `sudo` can only ask in a real terminal window. The installer
stops with a message if it is started any other way, or if it is started
with `sudo` (run it as yourself; it asks for `sudo` when it needs it).

What the installer does, in order. It prints each step as it goes.

1. Makes `sudo` forget any password it still remembers from earlier,
   then builds the program as you, with `cargo build --release`, and
   assembles the uninstaller as you (`scripts/assemble.sh`). That way
   nothing that runs during the build can act as root. If the build
   fails it stops here, before asking for your password.
2. Checks that the two install folders, and every folder above them,
   can be changed by root only. If anyone else could write there, they
   could swap the program that root runs, so the installer refuses.
3. Asks for your password.
4. Stops the watchdog if one is already installed.
5. Copies three files into place, owned by root: the program, the
   launchd job file and the uninstaller. It only copies the program and
   the uninstaller this run just built, and it refuses if any of the
   three files in the repository is a symlink.
6. Starts the watchdog and waits for its first log line.
7. Removes an old copy that an earlier version installed, if there is
   one and that is safe (see below).
8. Runs the health check (see below) and shows the result.

If a step fails after the old watchdog was stopped, the installer says
plainly that the watchdog is not running. If the health check fails, the
installer says so and ends with an error, but leaves the watchdog
installed so that you can look into it.

It is safe to run the installer again, for example after you pull a new
version.

### What gets installed

| File | What it is |
|---|---|
| `/Library/PrivilegedHelperTools/fseventsd-watchdog` | The program. |
| `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` | The uninstaller (see [Uninstall](#uninstall)). |
| `/Library/LaunchDaemons/local.fseventsd-watchdog.plist` | The launchd job. launchd is the part of macOS that starts background programs; this file tells it to start the watchdog at boot and to restart it if it stops. |
| `/var/log/fseventsd-watchdog.log` | The log file. It is created when the watchdog first runs. |
| `/var/run/fseventsd-watchdog/` | A small folder that only root can open. It holds one empty file, `lock`, that makes sure only one copy of the watchdog runs. The installer does not create it: the watchdog creates it each time it starts. macOS empties `/var/run` whenever the Mac starts up, so the watchdog recreates it at every boot. |

If `/Library/PrivilegedHelperTools` does not exist yet, the installer
creates it (root:wheel, mode 1755). The installer refuses to install if
anyone but root can change one of the folders above (or a folder above
them).

On upgrade, the installer removes an old copy in `/usr/local/libexec`,
where earlier versions installed the program, if that is safe: it must
be an ordinary file, and only root may be able to change the folders
above it; otherwise it leaves it there, with a message. The old copy is
not running either way.

### The "Background Items Added" notice

The first time you install, macOS shows a notification titled
**Background Items Added**, naming an item from an unidentified
developer. That is the watchdog, and the notice is expected.

The same item appears in System Settings, under
**General → Login Items & Extensions**. If you turn it off there, the
watchdog stops and does not start again until you turn it back on.

### It is not signed

The program is built on your own Mac from the source code in this
folder. It is not signed or notarized by Apple, which is why macOS calls
the developer "unidentified". Nothing is downloaded during the install
other than what `cargo` needs to build (one Rust library, `libc`). You
are trusting this source code and your own build of it, so read it, or
have someone you trust read it, before installing a program that runs
as root.

## Check that it is working

```sh
sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check
```

This only reads; it never restarts anything. It prints one line per
check, each ending in `[OK]` or `[FAIL]`, and a last line that is either
`OK` or `PROBLEMS:` followed by the checks that failed. A failed check
has a `hint:` line under it that says what to do. Healthy output looks
like this:

```text
watchdog job: running pid=400 last_exit=0  [OK]
watchdog log: newest line 0h5m ago  [OK]
fseventsd:    pid=1234 age=3h25m  [OK]
footprint:    100 MiB  [OK]
    searching the log (up to 60 s)...
warning:      none in the last 10 min  [OK]
last restart: none in log  [OK]
OK
```

Run it:

- after installing (the installer does this for you);
- after a macOS update, because an update can change the things the
  watchdog depends on;
- when the Mac feels slow, to see how much memory `fseventsd` is using
  and whether the watchdog is running.

It needs `sudo`: without it, the footprint check fails with the hint
`run with sudo`. For more detail under each check, add `--verbose`:

```sh
sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check --verbose
```

## Reading the log

```sh
tail -n 50 /var/log/fseventsd-watchdog.log
```

(If that says "Permission denied", put `sudo` in front of it.)

Each line is a time (in UTC, not your local time), a level (`INFO`,
`WARN` or `ERROR`), an event name and some details. The log grows by a
line an hour (a `status` line) plus a few lines whenever something
happens, so it stays small.

### How to tell that it worked

You will know after the next time `fseventsd` logs its warning. Look
for these two lines, in this order, within about 3 minutes of each
other and of the warning:

```text
2026-12-11T14:25:02Z INFO restart reason=warning pid=56148 footprint_mib=2048
2026-12-11T14:25:09Z INFO restarted new_pid=61234 after_ms=6500 sigkill=false
```

`restart reason=warning` means the watchdog saw the warning and told
`fseventsd` to stop. `restarted` means macOS started a fresh one. If you
see both, and the Mac did not stall, the watchdog did its job. A restart
for the size trigger says `restart reason=size` instead.

Other lines you may see:

- `skip` and `deferred`: the watchdog decided not to restart right now,
  and the line says why (for example, the 15-minute wait is not over).
- `rate` (a `WARN` line): more than 4 restarts in 2 hours. `fseventsd`
  is being restarted unusually often; look at what is creating so many
  file changes.
- `error`: something failed. The watchdog keeps running and tries again
  on its next check. Many error lines carry a hint.

## What a restart costs

Restarting `fseventsd` is safe, but not free. Apps that were watching
for file changes lose their place, so:

- **Time Machine** may do a slower "deep scan" on its next backup,
  because it can no longer trust its list of changed files.
- Editors, build tools, sync apps and Spotlight may rescan their
  folders, which uses some CPU and disk for a while.

That cost is small next to a stalled Mac, and it is the reason the
watchdog waits at least 15 minutes between restarts.

## Running it by hand

You do not need to. The installed copy runs all the time.

If you run `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog` with no
arguments while the installed watchdog is running, it logs an error with
the hint "the installed watchdog is already running; use --check to
inspect it" and exits. Only one copy may run, so that two copies cannot
each restart `fseventsd` on their own schedule.

The reverse also holds. If a copy that you started by hand gets the lock
first, the copy that launchd starts exits with the same "already
running" error, and launchd keeps starting it again until you stop your
copy (Control-C). So use `--check` to look, and leave the running to
launchd.

## Uninstall

In Terminal, run the uninstaller that the installer put in place:

```sh
sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall
```

Source installs made before the uninstaller existed do not have that
file. For those, run the script from your checkout instead (it works
for any install, and asks for your password itself):

```sh
cd ~/Developer/fseventsd-watchdog
./scripts/uninstall.sh
```

Either way, it stops the watchdog and removes the program, the
uninstaller and the launchd job file, and makes macOS forget the
installer package's receipt if there is one. If an earlier version
left a copy in `/usr/local/libexec`, it also removes that copy if that
is safe, as the installer does. It is safe to run more than once.

It keeps two things:

- The log file, `/var/log/fseventsd-watchdog.log`. It prints the path;
  delete the file yourself if you do not want it
  (`sudo rm /var/log/fseventsd-watchdog.log`).
- It leaves the lock folder, `/var/run/fseventsd-watchdog/`, where it
  is. The folder holds one empty file, macOS clears it the next time the
  Mac starts, and it does not get in the way of installing again. It
  stays because a copy of the watchdog that you started by hand is not
  stopped by the uninstaller and still holds the lock; deleting the
  lock under it would let a second copy start after the next install.
  If you did start a copy by hand, stop it yourself (Control-C).

Before it stops or removes anything, the uninstaller checks that only
root can change the folders the files are in (the same check the
installer makes). If one fails the check, it says which, and stops
without changing anything.

## For developers

The code is Rust, with `libc` as its only dependency.

```sh
cargo test
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo llvm-cov --fail-under-lines 100 --fail-under-functions 100 --fail-under-regions 100
```

The tests never use `sudo`, never run the installer and never signal a
process they did not start. The design is in
`docs/superpowers/specs/2026-12-09-fseventsd-watchdog-design.md`.
