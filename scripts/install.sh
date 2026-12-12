#!/bin/bash
#
# Installs fseventsd-watchdog as a root LaunchDaemon.
#
# Run it yourself, from Terminal, inside this repository:
#
#     ./scripts/install.sh
#
# It builds the program as you, and only then asks for your password so
# that root can put two files in place and start the job. (Before the
# build it makes sudo forget any password it still remembers, so that
# nothing in the build can use it.)
#
#     /usr/local/libexec/fseventsd-watchdog                    (the program)
#     /Library/LaunchDaemons/local.fseventsd-watchdog.plist    (the launchd job)
#
# Safe to run again: it stops the installed copy, replaces it and starts
# the new one. To remove everything, run ./scripts/uninstall.sh.
#
# Every system tool is called by its absolute path, so nothing in your
# PATH can stand in for it. The one exception is cargo, which lives in
# your home directory and only ever runs as you.

set -euo pipefail
unset CDPATH

# These must match src/config.rs and the plist; tests/scripts.rs checks.
readonly LABEL="local.fseventsd-watchdog"
# The folder above BIN_DIR. A Mac on which nothing was ever installed
# there may not have it yet.
readonly USR_LOCAL="/usr/local"
readonly BIN_DIR="/usr/local/libexec"
readonly BIN_DST="/usr/local/libexec/fseventsd-watchdog"
readonly BIN_TMP="/usr/local/libexec/.fseventsd-watchdog.new"
readonly PLIST_DIR="/Library/LaunchDaemons"
readonly PLIST_DST="/Library/LaunchDaemons/local.fseventsd-watchdog.plist"
readonly PLIST_TMP="/Library/LaunchDaemons/.local.fseventsd-watchdog.new"
readonly LOG_FILE="/var/log/fseventsd-watchdog.log"

# How long to wait for the old job to go away. launchd gives it 60 s
# (ExitTimeOut in the plist) before killing it.
readonly UNLOAD_WAIT_SECONDS=70
# How long to wait for the new job's first log line.
readonly START_WAIT_SECONDS=10

# The exit status of "launchctl print" for a job launchd does not know.
# (For a loaded job it is 0.)
readonly LAUNCHCTL_NO_SUCH_JOB=113

# How require_root_only_dir ends each of its refusals.
readonly REFUSAL="refusing to install"

# Prints a step heading.
step() {
  printf '\n==> %s\n' "${1}"
}

# Prints an error and stops the script.
die() {
  printf 'ERROR: %s\n' "${1}" >&2
  exit 1
}

# What launchd last said about the watchdog job; query_job sets both.
# job_state is "loaded", "absent" (launchd does not know the job), or
# "unknown" (launchctl failed in some other way, so there is no answer).
# launchctl_status is the exit status launchctl gave.
job_state="unknown"
launchctl_status=0

# Asks launchd about the watchdog job. Needs no root. Only status 0
# means loaded and only status 113 means absent. Any other status is no
# answer at all, and is never taken for "absent": the job may well be
# loaded. Callers read job_state; this function itself always succeeds.
query_job() {
  job_state="unknown"
  launchctl_status=0
  /bin/launchctl print "system/${LABEL}" >/dev/null 2>&1 || launchctl_status="$?"
  case "${launchctl_status}" in
    0) job_state="loaded" ;;
    "${LAUNCHCTL_NO_SUCH_JOB}") job_state="absent" ;;
    *) job_state="unknown" ;;
  esac
}

# True if launchd has the job loaded, false if launchd does not know
# it. Stops the script if launchd gave no clear answer. The argument is
# a sentence for that error, saying what has and has not been changed.
job_loaded_or_die() {
  query_job
  case "${job_state}" in
    loaded) return 0 ;;
    absent) return 1 ;;
  esac
  die "cannot tell whether the watchdog is loaded: /bin/launchctl print system/${LABEL} failed with status ${launchctl_status} (0 means loaded, ${LAUNCHCTL_NO_SUCH_JOB} means not loaded). ${1} Run this again."
}

# Waits until launchd says it does not know the job. While the job is
# loaded, or launchd gives no clear answer, it asks again once a second.
# Fails if launchd has not said so after UNLOAD_WAIT_SECONDS; job_state
# then holds the last answer.
wait_until_unloaded() {
  local tries="${UNLOAD_WAIT_SECONDS}"
  while :; do
    query_job
    if [ "${job_state}" = "absent" ]; then
      return 0
    fi
    if [ "${tries}" -le 0 ]; then
      return 1
    fi
    tries="$((tries - 1))"
    /bin/sleep 1
  done
}

# Stops the script after wait_until_unloaded gave up, and says why: the
# job is still loaded, or launchd never gave a clear answer. The
# argument says what was left alone.
die_not_unloaded() {
  if [ "${job_state}" = "loaded" ]; then
    die "the watchdog is still loaded after ${UNLOAD_WAIT_SECONDS} s; ${1}"
  fi
  die "cannot tell whether the watchdog has stopped: after ${UNLOAD_WAIT_SECONDS} s /bin/launchctl print system/${LABEL} still fails with status ${launchctl_status} (0 means loaded, ${LAUNCHCTL_NO_SUCH_JOB} means not loaded); ${1}. Run this again."
}

# Stops the script unless the directory can be changed by root only:
# a real directory (not a symlink), owned by root, not writable by its
# group or by everyone, and with no access-control entry that allows
# anything. If someone else could write here, they could swap the file
# that root is about to put in place or remove. Each refusal ends with
# REFUSAL. (scripts/install.sh and scripts/uninstall.sh have the same
# function, word for word; tests/scripts.rs checks.)
require_root_only_dir() {
  local dir="${1}"
  local info owner mode kind listing
  info="$(/usr/bin/stat -f '%u %Lp %HT' "${dir}")" || die "cannot inspect ${dir}; ${REFUSAL}"
  read -r owner mode kind <<<"${info}"
  [ "${kind}" = "Directory" ] || die "${dir} is not a plain directory (it is: ${kind}); ${REFUSAL}"
  [ "${owner}" = "0" ] || die "${dir} is not owned by root (owner uid ${owner}); ${REFUSAL}"
  case "${mode}" in
    [0-7][0-7][0-7]) ;;
    *) die "cannot read the permissions of ${dir} (got '${mode}'); ${REFUSAL}" ;;
  esac
  case "${mode}" in
    ?[2367]? | ??[2367]) die "${dir} is writable by its group or by everyone (mode ${mode}); ${REFUSAL}" ;;
  esac
  listing="$(/bin/ls -lde "${dir}")" || die "cannot list ${dir}; ${REFUSAL}"
  case "${listing}" in
    *" allow "*) die "${dir} has an access-control entry that allows other users in; ${REFUSAL}" ;;
  esac
}

# Stops the script if the path exists but is not an ordinary file. A
# symlink or a directory there would make the final move do something
# other than replace a file.
require_file_or_absent() {
  local path="${1}"
  if [ -L "${path}" ]; then
    die "${path} is a symlink; remove it yourself and run this again"
  fi
  if [ -e "${path}" ] && [ ! -f "${path}" ]; then
    die "${path} exists and is not an ordinary file; remove it yourself and run this again"
  fi
}

# Stops the script unless the path is an ordinary file and not a
# symlink. Root copies two files out of this repository (the program and
# the launchd job file); it must copy the file that was built and
# checked, never whatever a link in the repository points at.
require_plain_file() {
  local path="${1}"
  if [ -L "${path}" ]; then
    die "${path} is a symlink; refusing to install it"
  fi
  if [ ! -f "${path}" ]; then
    die "${path} is missing or is not an ordinary file; refusing to install it"
  fi
}

# Set to 1 from just before the old watchdog is stopped until the new
# one is started.
changing=0

# Runs when the script ends, also after Control-C. If it stopped
# part-way through the change, it asks launchd and says plainly whether
# a watchdog is running, or that it could not find out. It only prints:
# it never stops the script a second time. (shellcheck cannot see that
# the trap below calls it.)
# shellcheck disable=SC2329
on_exit() {
  local code="$?"
  if [ "${code}" -ne 0 ] && [ "${changing}" -eq 1 ]; then
    query_job
    case "${job_state}" in
      loaded)
        printf '\nThe install did not finish. launchd still has a watchdog job loaded.\n' >&2
        printf 'If it was being stopped, it can be gone within a minute, so check: sudo %s --check\n' "${BIN_DST}" >&2
        printf 'To finish the install, run ./scripts/install.sh again.\n' >&2
        ;;
      absent)
        printf '\nThe watchdog is NOT running.\nFix the problem above and run ./scripts/install.sh again.\n' >&2
        ;;
      *)
        printf '\nThe install did not finish, and it could not tell whether a watchdog is running\n' >&2
        printf '(/bin/launchctl print system/%s failed with status %s).\n' "${LABEL}" "${launchctl_status}" >&2
        printf 'To find out, run: sudo %s --check\n' "${BIN_DST}" >&2
        printf 'To finish the install, run ./scripts/install.sh again.\n' >&2
        ;;
    esac
  fi
}
trap on_exit EXIT

# --- Checks that need no password --------------------------------------

if [ "${EUID}" -eq 0 ]; then
  die "run as yourself from Terminal; it asks for sudo when needed"
fi
if ! [ -t 0 ]; then
  die "this must be run from a Terminal window: sudo needs a terminal to ask for your password (an AI agent's shell does not have one)"
fi

# The repository is the directory above this script.
script_path="${BASH_SOURCE[0]}"
case "${script_path}" in
  */*) script_dir="${script_path%/*}" ;;
  *) script_dir="." ;;
esac
cd -P "${script_dir}/.."
readonly REPO_DIR="${PWD}"
readonly BUILT="${REPO_DIR}/target/release/fseventsd-watchdog"
readonly PLIST_SRC="${REPO_DIR}/launchd/local.fseventsd-watchdog.plist"

[ -f "${REPO_DIR}/Cargo.toml" ] || die "${REPO_DIR} does not look like the fseventsd-watchdog repository"
require_plain_file "${PLIST_SRC}"
command -v cargo >/dev/null 2>&1 || die "cargo was not found. Install Rust from https://rustup.rs, open a new Terminal window and run this again"

# sudo remembers a password for a few minutes. While it does, anything
# the build runs could become root without asking. So forget it now; the
# password is asked for after the build.
step "Making sudo forget any password it remembers (sudo -k), so the build cannot use it"
/usr/bin/sudo -k

# The build must write to BUILT, and the file found there afterwards
# must come from this build, not an older one. So: ignore a build target
# set in the environment (cargo would write to target/<name>/release
# instead), and remove the previous output first. cargo puts the file
# back even when nothing needed compiling.
step "Building the program as you (cargo build, release mode)"
unset CARGO_BUILD_TARGET
/bin/rm -f "${BUILT}" || die "cannot remove the previous build output ${BUILT}; remove it yourself and run this again"
cargo build --release --locked --manifest-path "${REPO_DIR}/Cargo.toml" --target-dir "${REPO_DIR}/target"

step "Checking what was built"
if [ ! -e "${BUILT}" ] && [ ! -L "${BUILT}" ]; then
  die "the build did not produce ${BUILT}. The usual cause is a cargo config file that sets build.target, which makes cargo write somewhere else. Look for it in .cargo/config.toml here, in a folder above this one, or in ~/.cargo/config.toml, remove it and run this again"
fi
require_plain_file "${BUILT}"
"${BUILT}" --version
/usr/bin/plutil -lint "${PLIST_SRC}"

# /usr/local and the folder for the program inside it may not exist
# yet. Each is checked here if it is there (a symlink counts as there,
# and is refused); if it is missing, root creates it further down and
# it is checked then. A missing folder cannot have been put there by
# someone else in the meantime: the folder above it has just been shown
# to be changeable by root only.
step "Checking that only root can change the install directories"
for dir in "/" "/usr" "/Library" "${PLIST_DIR}"; do
  require_root_only_dir "${dir}"
done
if [ -e "${USR_LOCAL}" ] || [ -L "${USR_LOCAL}" ]; then
  require_root_only_dir "${USR_LOCAL}"
fi
if [ -e "${BIN_DIR}" ] || [ -L "${BIN_DIR}" ]; then
  require_root_only_dir "${BIN_DIR}"
fi
require_file_or_absent "${BIN_DST}"
require_file_or_absent "${PLIST_DST}"
printf 'ok\n'

# --- From here on, root is needed --------------------------------------

step "Asking for your password (sudo), to install as root"
/usr/bin/sudo -v || die "sudo did not accept the password; nothing was changed"

if [ ! -e "${USR_LOCAL}" ]; then
  step "Creating ${USR_LOCAL} (root:wheel, mode 0755)"
  /usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 0755 "${USR_LOCAL}"
fi
require_root_only_dir "${USR_LOCAL}"

if [ ! -e "${BIN_DIR}" ]; then
  step "Creating ${BIN_DIR} (root:wheel, mode 0755)"
  /usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 0755 "${BIN_DIR}"
fi
require_root_only_dir "${BIN_DIR}"

# From here until the new job is started, a failure (or Control-C, for
# example while waiting for the old job to stop) ends with a plain
# statement of whether a watchdog is running. If launchd gives no clear
# answer about the old job, nothing is stopped or replaced.
changing=1
if job_loaded_or_die "The installed watchdog was not stopped and no files were replaced."; then
  step "Stopping the installed watchdog (sudo /bin/launchctl bootout, by plist path)"
  if [ -f "${PLIST_DST}" ]; then
    /usr/bin/sudo /bin/launchctl bootout system "${PLIST_DST}" || true
  fi
  if job_loaded_or_die "The installed watchdog may have been stopped just now; no files were replaced."; then
    step "It is still loaded; stopping it by label (system/${LABEL})"
    /usr/bin/sudo /bin/launchctl bootout "system/${LABEL}" || true
  fi
  wait_until_unloaded || die_not_unloaded "no files were replaced"
fi

# Copy to a temporary name first, then rename. The rename swaps the
# whole file in one step and gives it a new identity on disk; macOS can
# kill a program whose file was overwritten in place. Each source is
# checked once more right before root copies it.
step "Installing ${BIN_DST} (root:wheel, mode 0755)"
/usr/bin/sudo /bin/rm -f "${BIN_TMP}" "${PLIST_TMP}"
require_plain_file "${BUILT}"
/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0755 "${BUILT}" "${BIN_TMP}"
/usr/bin/sudo /bin/mv -f "${BIN_TMP}" "${BIN_DST}"

step "Installing ${PLIST_DST} (root:wheel, mode 0644)"
require_plain_file "${PLIST_SRC}"
/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0644 "${PLIST_SRC}" "${PLIST_TMP}"
/usr/bin/sudo /bin/mv -f "${PLIST_TMP}" "${PLIST_DST}"

# Count the log's lines now, so that only lines written by the new job
# count as its start line. (The log is kept across installs.)
log_lines_before="$(/usr/bin/sudo /usr/bin/awk 'END { print NR }' "${LOG_FILE}" 2>/dev/null)" || log_lines_before=0
case "${log_lines_before}" in
  "" | *[!0-9]*) log_lines_before=0 ;;
esac

step "Starting the watchdog (sudo /bin/launchctl bootstrap system ${PLIST_DST})"
if ! /usr/bin/sudo /bin/launchctl bootstrap system "${PLIST_DST}"; then
  die "launchctl bootstrap failed. If macOS showed a Background Items notice, check that the item is turned on in System Settings > General > Login Items & Extensions"
fi
changing=0

step "Waiting up to ${START_WAIT_SECONDS} s for the watchdog's start line in ${LOG_FILE}"
saw_start=0
tries="${START_WAIT_SECONDS}"
while [ "${tries}" -gt 0 ]; do
  if /usr/bin/sudo /usr/bin/awk -v "skip=${log_lines_before}" 'NR > skip && index($0, " start ") { found = 1 } END { exit !found }' "${LOG_FILE}" 2>/dev/null; then
    saw_start=1
    break
  fi
  tries="$((tries - 1))"
  /bin/sleep 1
done
if [ "${saw_start}" -eq 1 ]; then
  printf 'started\n'
else
  printf 'no start line appeared within %s s\n' "${START_WAIT_SECONDS}"
fi

step "Running the health check (sudo ${BIN_DST} --check)"
if /usr/bin/sudo "${BIN_DST}" --check; then
  check_ok=1
else
  check_ok=0
fi

step "Summary"
printf 'Program:      %s\n' "${BIN_DST}"
printf 'launchd job:  %s\n' "${PLIST_DST}"
printf 'Log file:     %s\n' "${LOG_FILE}"
printf 'Health check: sudo %s --check\n' "${BIN_DST}"
printf 'Uninstall:    %s/scripts/uninstall.sh\n' "${REPO_DIR}"

if [ "${check_ok}" -ne 1 ] || [ "${saw_start}" -ne 1 ]; then
  if [ "${check_ok}" -ne 1 ]; then
    printf '\nERROR: the watchdog is installed, but the health check found problems.\n' >&2
    printf 'Read the lines marked FAIL above and the end of %s.\n' "${LOG_FILE}" >&2
    printf 'When fixed, run: sudo %s --check\n' "${BIN_DST}" >&2
  else
    printf '\nERROR: the watchdog is installed and the health check passed, but no start line appeared in %s within %s s.\n' "${LOG_FILE}" "${START_WAIT_SECONDS}" >&2
    printf 'It may only have been slow to start. Read the end of %s for a line with the word start or an error.\n' "${LOG_FILE}" >&2
    printf 'Then run the health check again: sudo %s --check\n' "${BIN_DST}" >&2
  fi
  exit 1
fi

printf '\nInstalled and running.\n'
exit 0
