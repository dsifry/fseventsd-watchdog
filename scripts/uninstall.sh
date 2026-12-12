#!/bin/bash
#
# Removes fseventsd-watchdog.
#
# Run it yourself, from Terminal:
#
#     ./scripts/uninstall.sh
#
# It stops the launchd job and removes the program and the launchd
# plist. It keeps the log file and tells you where it is. It also leaves
# the watchdog's lock folder in /var/run alone (see the end of this
# script for why). Safe to run again: anything already gone is skipped.
#
# Before it stops or removes anything, it checks that only root can
# change the folders the files are in, as the installer does. Root
# deletes by path; in a folder that someone else can change, that path
# could have been pointed at another file.

set -euo pipefail
unset CDPATH

# These must match src/config.rs and scripts/install.sh;
# tests/scripts.rs checks.
readonly LABEL="local.fseventsd-watchdog"
readonly BIN_DST="/usr/local/libexec/fseventsd-watchdog"
readonly BIN_TMP="/usr/local/libexec/.fseventsd-watchdog.new"
readonly PLIST_DST="/Library/LaunchDaemons/local.fseventsd-watchdog.plist"
readonly PLIST_TMP="/Library/LaunchDaemons/.local.fseventsd-watchdog.new"
# The watchdog's lock folder. Only named here to say that it is kept.
readonly LOCK_DIR="/var/run/fseventsd-watchdog"
readonly LOG_FILE="/var/log/fseventsd-watchdog.log"

# How long to wait for the job to go away. launchd gives it 60 s
# (ExitTimeOut in the plist) before killing it.
readonly UNLOAD_WAIT_SECONDS=70

# The exit status of "launchctl print" for a job launchd does not know.
# (For a loaded job it is 0.)
readonly LAUNCHCTL_NO_SUCH_JOB=113

# How require_root_only_dir ends each of its refusals. It is true
# because every folder is checked before anything is stopped or removed.
readonly REFUSAL="nothing was stopped or removed"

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

# Stops the script unless every folder above the file (an absolute
# path), from / down to the folder the file is in, can be changed by
# root only.
require_root_only_parents() {
  local rest="${1#/}"
  local dir=""
  require_root_only_dir "/"
  while [ "${rest}" != "${rest#*/}" ]; do
    dir="${dir}/${rest%%/*}"
    rest="${rest#*/}"
    require_root_only_dir "${dir}"
  done
}

# The files that plan_removal found and whose folders it checked: each
# path followed by a colon, after a leading colon.
planned_files=":"

# Looks at each file given. One that is not there is skipped. For one
# that is there, every folder above it must pass the root-only check,
# or the script stops; then the file is added to planned_files.
plan_removal() {
  local path
  for path in "$@"; do
    if path_exists "${path}"; then
      require_root_only_parents "${path}"
      planned_files="${planned_files}${path}:"
    fi
  done
}

# True if plan_removal listed the file.
planned() {
  case "${planned_files}" in
    *":${1}:"*) return 0 ;;
  esac
  return 1
}

if [ "${EUID}" -eq 0 ]; then
  die "run as yourself from Terminal; it asks for sudo when needed"
fi
if ! [ -t 0 ]; then
  die "this must be run from a Terminal window: sudo needs a terminal to ask for your password (an AI agent's shell does not have one)"
fi

# Which of the files are there: the program, the launchd plist, and the
# temporary names a failed install could have left behind. Not the log.
# The folders above each one found are checked now, before anything is
# stopped or removed, so a refusal leaves everything as it was. This
# needs no password.
step "Checking that only root can change the folders the installed files are in"
plan_removal "${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}"
printf 'ok\n'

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

# Only the files found above are removed. A file that has appeared since
# then is left alone (the folders above it were not checked); running
# this again takes care of it.
for path in "${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}"; do
  if planned "${path}"; then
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
# The lock folder (and the empty lock file in it) is left where it is,
# on purpose. A watchdog that you started by hand is not a launchd job,
# so the steps above do not stop it, and it keeps the lock file open.
# If the file were deleted, the next install would make a new one, both
# copies would hold "the" lock, and two watchdogs would run. Left in
# place, the lock keeps working. It costs nothing: macOS empties
# /var/run every time the Mac starts, and an empty lock file does not
# stop a new install from taking the lock. (An older version kept its
# lock file directly in /var/run; that one is left alone for the same
# reasons, and because other system users can change /var/run, so root
# must not delete by path in it.)
if path_exists "${LOCK_DIR}"; then
  printf 'Kept the lock folder: %s\n' "${LOCK_DIR}"
  printf 'It holds one empty file. macOS clears it the next time the Mac starts,\n'
  printf 'and it does not get in the way of installing again.\n'
fi
exit 0
