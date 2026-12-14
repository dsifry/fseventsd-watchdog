# fseventsd-watchdog

A small background program for macOS that restarts `fseventsd` before a
memory leak in it can stall your Mac.

Project page: <https://dsifry.github.io/fseventsd-watchdog/>

## Install

Download the installer, open it and follow the steps:
<https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/fseventsd-watchdog.pkg>
(macOS 15 or later, Apple silicon and Intel).

**Not yet available: first signed release coming soon.** Until it is
published, that link does not work; install from the source code
instead, as described in [Build from source](#build-from-source).

What you will see when you install the package:

1. Open the downloaded `fseventsd-watchdog.pkg`. Installer opens and
   shows a Welcome page and a Read Me.
2. Click Continue, then Install. Installer asks for the password of an
   administrator account on this Mac.
3. Installer says the installation was successful. The watchdog is
   already running.

To check the download before you open it, see
[Signed and notarized releases](#signed-and-notarized-releases).

### The "Background Items Added" notice

After either kind of install, macOS shows a notification titled
**Background Items Added**. That is the watchdog, and the notice is
expected. It may appear again after an upgrade. For the package it names
the developer from the signature; for a copy you built yourself it names
an item from an unidentified developer.

The same item appears in System Settings, under
**General → Login Items & Extensions**. If you turn it off there, the
watchdog stops and does not start again until you turn it back on. To
install again, turn it back on first.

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

If you installed Hixie's fseventsd watchdog, installing this one
replaces only his launchd file, because both use the same launchd name
(`local.fseventsd-watchdog`). His script stops running. His other files
are left alone.

## Build from source

Use this route if you would rather build the program yourself, or until
the first signed release is published.

What you need:

- A Mac with macOS 15 or later. It was built and tested on Apple silicon
  with macOS 26.
- Rust, to build it. If `cargo --version` does not work in Terminal,
  install Rust from <https://rustup.rs> and open a new Terminal window.
- An administrator account, because installing needs `sudo`.

Open the **Terminal** app, go to your copy of the source code and run
the installer:

```sh
git clone https://github.com/dsifry/fseventsd-watchdog.git ~/Developer/fseventsd-watchdog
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
8. Runs the health check (see [Check that it's working](#check-that-its-working))
   and shows the result.

If a step fails after the old watchdog was stopped, the installer says
plainly that the watchdog is not running. If the health check fails, the
installer says so and ends with an error, but leaves the watchdog
installed so that you can look into it.

It is safe to run the installer again, for example after you pull a new
version.

### What gets installed

Both routes install the same files.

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

## Signed and notarized releases

The installer package on the releases page is signed with an Apple
Developer ID, Team ID `TEAM-ID-PLACEHOLDER`. The signature shows who
made it and that nobody changed it since. It is also notarized: Apple's
automated service scanned it for known malware before it was released.
Notarization is not a review: no one at Apple read the code, and it is
not an endorsement.

To check your download, run this in Terminal:

```sh
pkgutil --check-signature ~/Downloads/fseventsd-watchdog.pkg
```

If your browser saved the file under another name, such as
`fseventsd-watchdog-1.pkg`, use that name in the commands here. The
lines that matter look like this (some lines are left out):

```text
   Status: signed by a developer certificate issued by Apple for distribution
   Notarization: trusted by the Apple notary service
   ...
    1. Developer ID Installer: DEVELOPER-NAME-PLACEHOLDER (TEAM-ID-PLACEHOLDER)
```

If the Team ID in brackets is not `TEAM-ID-PLACEHOLDER`, do not open the
file.

Each installer is built and signed by GitHub Actions from the public
source; each release run's log lists the SHA-256 of the packages it
made (see the
[release workflow runs](https://github.com/dsifry/fseventsd-watchdog/actions/workflows/release.yml);
GitHub deletes these logs after its retention period). Each release
also has a `SHA256SUMS` file. It checks that your download arrived
intact; it does not show who made it (the signature does that).
Download
[SHA256SUMS from the latest release](https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/SHA256SUMS)
into the same folder as the installer, then run:

```sh
cd ~/Downloads
shasum -a 256 -c SHA256SUMS --ignore-missing
```

The line must read `fseventsd-watchdog.pkg: OK`;
anything else means your file was not checked (for example, `SHA256SUMS: no file was verified` means the installer
is not in that folder under that name). If your browser renamed the
file, rename it back to `fseventsd-watchdog.pkg` first.

### If you build it yourself, it is not signed

A copy built with `./scripts/install.sh` is built on your own Mac from
the source code in your checkout. It is not signed or notarized by
Apple, which is why macOS calls the developer "unidentified". The
build downloads one Rust library, `libc`. If you installed Rust with
rustup, the first build also downloads the Rust version this project
pins in `rust-toolchain.toml` (1.100.1, with its tools and its parts
for both Apple silicon and Intel), a few hundred megabytes from the
Rust project. You are trusting this source code and your
own build of it, so read it, or have someone you trust read it, before
installing a program that runs as root.

## Check that it's working

Without Terminal: open Activity Monitor (in Applications > Utilities),
choose View > All Processes, and look for `fseventsd-watchdog` in the
list.

With Terminal (in Finder, choose Go > Utilities, then open Terminal),
run:

```sh
sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check
```

Terminal asks for your password. The password is not shown while you
type it; type it and press Return. The check only reads; it never
restarts anything. It prints one line per check, each ending in `[OK]`
or `[FAIL]`. A healthy result ends with `OK`, like this:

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

If it does not say `OK`, the last line starts with `PROBLEMS:`, and each
failed check has a `hint:` line under it that says what to do. The
common ones:

- `turn it on in System Settings → General → Login Items & Extensions, or reinstall`:
  the watchdog is switched off or not running. Turn it on, or install
  it again (open the installer package, or run `./scripts/install.sh`).
- `run with sudo`: put `sudo` in front of the command, as shown above.

Run it:

- after installing (the source installer does this for you);
- after a macOS update, because an update can change the things the
  watchdog depends on;
- when the Mac feels slow, to see how much memory `fseventsd` is using
  and whether the watchdog is running.

For more detail under each check, add `--verbose`:

```sh
sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check --verbose
```

## If the install fails

**The installer package:**

1. Open System Settings > General > Login Items & Extensions and turn on
   fseventsd-watchdog if you turned it off. Then open the installer
   again.
2. If it still fails, find the reason: in Installer, choose
   Window > Installer Log, pick "Show All Logs" in its menu, and type
   `fseventsd-watchdog:` in the search box of the log window.
3. Fix what that line says, and open the installer again. If the line
   names a folder and says `it is not safe to install there`, see
   [If a folder is not safe](#if-a-folder-is-not-safe) below.

**`./scripts/install.sh`:** it prints the reason in Terminal, on a line
that starts with `ERROR:`. Fix what that line says and run
`./scripts/install.sh` again. If the line names a folder and ends
`refusing to install`, see
[If a folder is not safe](#if-a-folder-is-not-safe) below.

Either way, if the failure came after the old copy was stopped, the
watchdog stays stopped until you run the installer again.

### If it says an old copy was left in place

Earlier versions installed the program in another folder, and the
installer removes that old copy when it is safe to. When it is not,
the installer prints (in Terminal, or in the Installer Log for the
package) a line that says `left OLD-COPY in place` or
`could not remove OLD-COPY`, with the old copy's path in place of
`OLD-COPY`, and ends
`it is not running, so delete it yourself if you want it gone`.
The install itself worked: the new watchdog is installed and running.
The old copy is harmless, because it is not running. What to do
depends on the reason in the line:

- `a folder above it can be changed by users other than root`, or
  `it is not a plain file`: leave it in place. Another user may be able
  to swap a folder above it, so deleting the path as root could delete
  something else. If you want it gone,
  [open an issue](https://github.com/dsifry/fseventsd-watchdog/issues) and paste the line.
- `could not remove`: If you recognise the path, you can delete it
  yourself with `sudo rm` and the path from the line. If you are not
  sure, open an issue and paste the line.

### If a folder is not safe

Before it changes anything, the installer (and the uninstaller) checks
that only root can change the folders it works in: `/`, `/Library`,
`/Library/LaunchDaemons` and `/Library/PrivilegedHelperTools`. If anyone
else could change one of them, they could swap the program that runs as
root, so it stops. The line names the folder and says
`it is not safe to install there` or `refusing to install` (from the
installers) or `nothing was stopped or removed` (from the
uninstallers), for example:

```text
fseventsd-watchdog: /Library/LaunchDaemons is writable by its group or by everyone (mode 775); it is not safe to install there; ...
```

These folders normally belong to the system, so something else changed
them, often other software. If the folder named is not one you
recognise from the list above, or you are not sure, do not change it.
Instead, [open an issue on GitHub](https://github.com/dsifry/fseventsd-watchdog/issues)
and paste the line.

Otherwise, find the message in the line and run the command next to it
in Terminal, with the folder from the line in place of `FOLDER`. Each
one puts back macOS's normal setting for that folder.

- `is not owned by root`: the folder belongs to another user. Run
  `sudo chown root:wheel FOLDER`
- `is writable by its group or by everyone`: other users may change
  it. Run `sudo chmod go-w FOLDER`
- `has an access-control entry that allows other users in`: an extra
  permission rule lets other users change it. These folders
  normally have no extra rules, so an `allow` rule was added by other
  software.
  Run `ls -led FOLDER` to list the folder's rules, each with a number in
  front of it. Find the rule that says `allow` and run
  `sudo chmod -a# N FOLDER`, with that rule's number in place of `N`.
  Do not remove rules that say `deny`. If more than one rule says
  `allow`, remove them one at a time and run `ls -led FOLDER` again
  before each, because the numbers change.

Any other message about a folder (for example, that it is not a plain
directory): do not change it; open an issue and paste the line.

Then run the installer again. If the uninstaller stopped, run the
uninstaller again.

## Updating

To see which version you have, run this in Terminal (no password
needed):

```sh
/Library/PrivilegedHelperTools/fseventsd-watchdog --version
```

Compare it with the newest version on the
[releases page on GitHub](https://github.com/dsifry/fseventsd-watchdog/releases).

- **Package:** [download the latest installer](https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/fseventsd-watchdog.pkg)
  and open it. It upgrades in place. It also replaces a copy you built
  from the source code, and removes the old copy in `/usr/local/libexec` if that is safe.
- **Source:** in your checkout, run `git pull`, then `./scripts/install.sh`
  again.

To hear about new versions, watch the repository's releases on GitHub
(Watch > Custom > Releases), or subscribe to the releases feed,
<https://github.com/dsifry/fseventsd-watchdog/releases.atom>, in a feed
reader.

## Uninstall

Either
[download the uninstaller (Uninstall-fseventsd-watchdog.pkg)](https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/Uninstall-fseventsd-watchdog.pkg)
and open it, or run this in Terminal:

```sh
sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall
```

Source installs made before the uninstaller existed do not have that
file. For those, use the uninstall package, or run the script from your
checkout (it works for any install, and asks for your password itself):

```sh
cd ~/Developer/fseventsd-watchdog
./scripts/uninstall.sh
```

Whichever you use, it stops the watchdog and removes the program, the
uninstaller and the launchd job file, and makes macOS forget the
installer package's receipt if there is one. If an earlier version
left a copy in `/usr/local/libexec`, it also removes that copy if that
is safe, as the installer does. It is safe to run more than once.

If it fails, it says why and gives the next step:

- The Terminal commands print their messages in Terminal: read the
  `fseventsd-watchdog:` line (or, for `./scripts/uninstall.sh`, the
  `ERROR:` line) there.
- For the uninstall package, choose Window > Installer Log in Installer,
  pick "Show All Logs" and search for `fseventsd-watchdog:`. Then open
  the uninstaller again.
- If the line names a folder and says `nothing was stopped or removed`,
  see [If a folder is not safe](#if-a-folder-is-not-safe).

Before it stops or removes anything, the uninstaller checks that only
root can change the folders the files are in (the same check the
installer makes). If one fails the check, it says which, and stops
without changing anything.

It keeps two things:

- The log file, `/var/log/fseventsd-watchdog.log`, so you can still see
  what the watchdog did. Delete it yourself if you no longer want it
  (`sudo rm /var/log/fseventsd-watchdog.log`).
- It leaves the lock folder, `/var/run/fseventsd-watchdog/`, where it
  is. The folder holds one empty file, macOS clears it the next time the
  Mac starts, and it does not get in the way of installing again. It
  stays because a copy of the watchdog that you started by hand is not
  stopped by the uninstaller and still holds the lock; deleting the
  lock under it would let a second copy start after the next install.
  If you did start a copy by hand, stop it yourself (Control-C).

When Apple ships a fix for the leak in macOS, you no longer need the
watchdog. Uninstall it then.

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

## Licence

fseventsd-watchdog is free software, licensed under the GNU General
Public License version 3 or later (`GPL-3.0-or-later`); see `LICENSE`.
This project is not affiliated with Apple.
