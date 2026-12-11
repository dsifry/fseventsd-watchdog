#!/bin/bash
#
# Removes fseventsd-watchdog.
#
# Run it yourself, from Terminal:
#
#     ./scripts/uninstall.sh
#
# It stops the launchd job and removes the program, the launchd plist,
# the lock file and the lock file's folder. It keeps the log file and
# tells you where it is. Safe to run again: anything already gone is
# skipped.

set -euo pipefail
unset CDPATH

# These must match src/config.rs and scripts/install.sh;
# tests/scripts.rs checks.
readonly LABEL="local.fseventsd-watchdog"
readonly BIN_DST="/usr/local/libexec/fseventsd-watchdog"
readonly BIN_TMP="/usr/local/libexec/.fseventsd-watchdog.new"
readonly PLIST_DST="/Library/LaunchDaemons/local.fseventsd-watchdog.plist"
readonly PLIST_TMP="/Library/LaunchDaemons/.local.fseventsd-watchdog.new"
readonly LOCK_DIR="/var/run/fseventsd-watchdog"
readonly LOCK_FILE="/var/run/fseventsd-watchdog/lock"
# Where the lock file was before it moved into LOCK_DIR.
readonly OLD_LOCK_FILE="/var/run/fseventsd-watchdog.lock"
readonly LOG_FILE="/var/log/fseventsd-watchdog.log"

# How long to wait for the job to go away. launchd gives it 60 s
# (ExitTimeOut in the plist) before killing it.
readonly UNLOAD_WAIT_SECONDS=70

# The exit status of "launchctl print" for a job launchd does not know.
# (For a loaded job it is 0.)
readonly LAUNCHCTL_NO_SUCH_JOB=113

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

# True if something exists at the path, as seen by root. Only root can
# look inside the lock folder. (Defined here, after the checks above, so
# that no sudo line comes before them.)
root_path_exists() {
  /usr/bin/sudo /bin/test -e "${1}" || /usr/bin/sudo /bin/test -L "${1}"
}

removed=0

if job_loaded_or_die "Nothing was changed."; then
  step "Stopping the watchdog (sudo /bin/launchctl bootout, by plist path)"
  if [ -f "${PLIST_DST}" ]; then
    /usr/bin/sudo /bin/launchctl bootout system "${PLIST_DST}" || true
  fi
  if job_loaded_or_die "The watchdog may have been stopped just now; no files were removed."; then
    step "It is still loaded; stopping it by label (system/${LABEL})"
    /usr/bin/sudo /bin/launchctl bootout "system/${LABEL}" || true
  fi
  wait_until_unloaded || die_not_unloaded "no files were removed"
  removed=1
fi

# The program, the launchd plist, a lock file left by an older version,
# and the temporary names a failed install could have left behind. Not
# the log.
for path in "${BIN_DST}" "${PLIST_DST}" "${OLD_LOCK_FILE}" "${BIN_TMP}" "${PLIST_TMP}"; do
  if path_exists "${path}"; then
    step "Removing ${path}"
    /usr/bin/sudo /bin/rm -f "${path}"
    if path_exists "${path}"; then
      die "${path} is still there"
    fi
    removed=1
  fi
done

# The lock file and its folder. The watchdog creates the folder as a
# real directory that only root can get into, with only the lock file
# in it. Anything else under that name is left for you to look at: root
# never follows a symlink here, and the folder is removed with rmdir,
# which only removes an empty directory.
if path_exists "${LOCK_DIR}"; then
  if [ -L "${LOCK_DIR}" ]; then
    die "${LOCK_DIR} is a symlink, which the watchdog never creates. Look at it (ls -l ${LOCK_DIR}), remove it yourself, and run this again"
  fi
  if [ ! -d "${LOCK_DIR}" ]; then
    die "${LOCK_DIR} is not a folder, which the watchdog never creates. Look at it (ls -l ${LOCK_DIR}), remove it yourself, and run this again"
  fi
  step "Looking for ${LOCK_FILE} (sudo: only root can see into ${LOCK_DIR})"
  if root_path_exists "${LOCK_FILE}"; then
    step "Removing ${LOCK_FILE}"
    /usr/bin/sudo /bin/rm -f "${LOCK_FILE}"
    if root_path_exists "${LOCK_FILE}"; then
      die "${LOCK_FILE} is still there"
    fi
  fi
  step "Removing ${LOCK_DIR}"
  /usr/bin/sudo /bin/rmdir "${LOCK_DIR}" || die "could not remove ${LOCK_DIR}. It may hold something other than the lock file; look inside (sudo ls -la ${LOCK_DIR}), then run this again"
  if path_exists "${LOCK_DIR}"; then
    die "${LOCK_DIR} is still there"
  fi
  removed=1
fi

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
