#!/bin/bash
#
# Removes fseventsd-watchdog.
#
# Run it yourself, from Terminal:
#
#     ./scripts/uninstall.sh
#
# It stops the launchd job and removes the program, the launchd plist
# and the lock file. It keeps the log file and tells you where it is.
# Safe to run again: anything already gone is skipped.

set -euo pipefail
unset CDPATH

# These must match src/config.rs and scripts/install.sh;
# tests/scripts.rs checks.
readonly LABEL="local.fseventsd-watchdog"
readonly BIN_DST="/usr/local/libexec/fseventsd-watchdog"
readonly BIN_TMP="/usr/local/libexec/.fseventsd-watchdog.new"
readonly PLIST_DST="/Library/LaunchDaemons/local.fseventsd-watchdog.plist"
readonly PLIST_TMP="/Library/LaunchDaemons/.local.fseventsd-watchdog.new"
readonly LOCK_FILE="/var/run/fseventsd-watchdog.lock"
readonly LOG_FILE="/var/log/fseventsd-watchdog.log"

# How long to wait for the job to go away. launchd gives it 60 s
# (ExitTimeOut in the plist) before killing it.
readonly UNLOAD_WAIT_SECONDS=70

# Prints a step heading.
step() {
  printf '\n==> %s\n' "${1}"
}

# Prints an error and stops the script.
die() {
  printf 'ERROR: %s\n' "${1}" >&2
  exit 1
}

# True while launchd knows the watchdog job. Needs no root.
job_loaded() {
  /bin/launchctl print "system/${LABEL}" >/dev/null 2>&1
}

# Waits until launchd no longer knows the job. Fails if it still does
# after UNLOAD_WAIT_SECONDS.
wait_until_unloaded() {
  local tries="${UNLOAD_WAIT_SECONDS}"
  while job_loaded; do
    if [ "${tries}" -le 0 ]; then
      return 1
    fi
    tries="$((tries - 1))"
    /bin/sleep 1
  done
  return 0
}

# True if something exists at the path, including a dangling symlink.
path_exists() {
  [ -e "${1}" ] || [ -L "${1}" ]
}

if [ "${EUID}" -eq 0 ]; then
  die "run as yourself from Terminal; it asks for sudo when needed"
fi
if ! [ -t 0 ]; then
  die "this must be run from a Terminal window: sudo needs a terminal to ask for your password (an AI agent's shell does not have one)"
fi

removed=0

if job_loaded; then
  step "Stopping the watchdog (sudo /bin/launchctl bootout, by plist path)"
  if [ -f "${PLIST_DST}" ]; then
    /usr/bin/sudo /bin/launchctl bootout system "${PLIST_DST}" || true
  fi
  if job_loaded; then
    step "It is still loaded; stopping it by label (system/${LABEL})"
    /usr/bin/sudo /bin/launchctl bootout "system/${LABEL}" || true
  fi
  wait_until_unloaded || die "the watchdog is still loaded after ${UNLOAD_WAIT_SECONDS} s; no files were removed"
  removed=1
fi

# The program, the launchd plist, the lock file, and the temporary
# names a failed install could have left behind. Not the log.
for path in "${BIN_DST}" "${PLIST_DST}" "${LOCK_FILE}" "${BIN_TMP}" "${PLIST_TMP}"; do
  if path_exists "${path}"; then
    step "Removing ${path}"
    /usr/bin/sudo /bin/rm -f "${path}"
    if path_exists "${path}"; then
      die "${path} is still there"
    fi
    removed=1
  fi
done

step "Summary"
if [ "${removed}" -eq 1 ]; then
  printf 'fseventsd-watchdog is uninstalled.\n'
else
  printf 'Nothing to remove: fseventsd-watchdog is not installed.\n'
fi
if path_exists "${LOG_FILE}"; then
  printf 'Kept the log: %s\n' "${LOG_FILE}"
  printf 'Delete it yourself if you no longer want it.\n'
else
  printf 'There is no log file at %s.\n' "${LOG_FILE}"
fi
exit 0
