# shellcheck shell=bash
# shellcheck disable=SC2154  # AS_ROOT, REFUSAL and AGAIN are set by the including script
#
# The root-side logic of fseventsd-watchdog's install and uninstall,
# shared by every script that installs or removes it. scripts/install.sh
# and scripts/uninstall.sh source this file; files that run as root are
# built with it inlined, so they never load anything at run time.
#
# It is never run on its own. The including script defines, before this
# file:
#
#   die          prints an error and stops the script
#   step         prints a step heading
#   fail_closed  stops the script when the job could not be shown to be
#                stopped (launchd gave no clear answer, or it stayed loaded)
#   REFUSAL      how require_root_only_dir ends each refusal
#   AGAIN        how an error asks the user to try again
#   AS_ROOT      the prefix of every command that needs root:
#                /usr/bin/sudo in scripts the user runs, empty in
#                scripts that already run as root
#
# AS_ROOT is always expanded as ${AS_ROOT:+"$AS_ROOT"}, so an empty
# value adds no empty argument. This file prints nothing itself.

# shellcheck disable=SC2034  # each including script uses a subset
{
# These must match src/config.rs and the plist; tests/scripts.rs checks.
readonly LABEL="local.fseventsd-watchdog"
readonly BIN_DIR="/Library/PrivilegedHelperTools"
readonly BIN_DST="/Library/PrivilegedHelperTools/fseventsd-watchdog"
readonly BIN_TMP="/Library/PrivilegedHelperTools/.fseventsd-watchdog.new"
readonly PLIST_DIR="/Library/LaunchDaemons"
readonly PLIST_DST="/Library/LaunchDaemons/local.fseventsd-watchdog.plist"
readonly PLIST_TMP="/Library/LaunchDaemons/.local.fseventsd-watchdog.new"
readonly LOG_FILE="/var/log/fseventsd-watchdog.log"
# The uninstall helper, installed beside the program, and its
# temporary name.
readonly HELPER_DST="/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall"
readonly HELPER_TMP="/Library/PrivilegedHelperTools/.fseventsd-watchdog-uninstall.new"
# The installer package's identifier: its receipt is forgotten on
# uninstall.
readonly PKG_ID="io.github.dsifry.fseventsd-watchdog"
# The watchdog's lock folder. Only named to say that it is kept.
readonly LOCK_DIR="/var/run/fseventsd-watchdog"

# Where earlier versions installed the program, and the temporary
# name an interrupted install there could have left. Only
# remove_old_location looks at them.
readonly OLD_BIN_DST="/usr/local/libexec/fseventsd-watchdog"
readonly OLD_BIN_TMP="/usr/local/libexec/.fseventsd-watchdog.new"

# How long to wait for the old job to go away. launchd gives it 60 s
# (ExitTimeOut in the plist) before killing it.
readonly UNLOAD_WAIT_SECONDS=70
# How long to wait for the new job's first log line.
readonly START_WAIT_SECONDS=10

# The exit status of "launchctl print" for a job launchd does not know.
# (For a loaded job it is 0.)
readonly LAUNCHCTL_NO_SUCH_JOB=113

# What launchd last said about the watchdog job; query_job sets both.
# job_state is "loaded", "absent" (launchd does not know the job), or
# "unknown" (launchctl failed in some other way, so there is no answer).
# launchctl_status is the exit status launchctl gave.
job_state="unknown"
launchctl_status=0

# The files that plan_removal found and whose folders it checked: each
# path followed by a colon, after a leading colon.
planned_files=":"

# Set to 1 by stop_job once it has stopped a loaded job.
stopped=0
# Set to 1 by start_job_and_wait_for_start_line once the new job wrote
# its start line.
saw_start=0
# Set to 1 by remove_old_location once it has removed an old copy.
old_removed=0
# Set to 1 by forget_receipt once it has forgotten the installer
# package's receipt.
receipt_forgotten=0
}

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
  fail_closed "cannot tell whether the watchdog is loaded: /bin/launchctl print system/${LABEL} failed with status ${launchctl_status} (0 means loaded, ${LAUNCHCTL_NO_SUCH_JOB} means not loaded). ${1} Run this again."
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
    fail_closed "the watchdog is still loaded after ${UNLOAD_WAIT_SECONDS} s; ${1}"
  fi
  fail_closed "cannot tell whether the watchdog has stopped: after ${UNLOAD_WAIT_SECONDS} s /bin/launchctl print system/${LABEL} still fails with status ${launchctl_status} (0 means loaded, ${LAUNCHCTL_NO_SUCH_JOB} means not loaded); ${1}. Run this again."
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
# REFUSAL.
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

# Stops the script if the path exists but is not an ordinary file. A
# symlink or a directory there would make the final move do something
# other than replace a file.
# shellcheck disable=SC2329  # not every including script calls it
require_file_or_absent() {
  local path="${1}"
  if [ -L "${path}" ]; then
    die "${path} is a symlink; remove it yourself and ${AGAIN}"
  fi
  if [ -e "${path}" ] && [ ! -f "${path}" ]; then
    die "${path} exists and is not an ordinary file; remove it yourself and ${AGAIN}"
  fi
}

# Stops the script unless the path is an ordinary file and not a
# symlink. Root copies three files out of this repository (the program,
# the launchd job file, and the uninstall helper assembled into
# target/pkg); it must copy the file that was built and checked, never
# whatever a link in the repository points at.
# shellcheck disable=SC2329  # not every including script calls it
require_plain_file() {
  local path="${1}"
  if [ -L "${path}" ]; then
    die "${path} is a symlink; refusing to install it"
  fi
  if [ ! -f "${path}" ]; then
    die "${path} is missing or is not an ordinary file; refusing to install it"
  fi
}

# Looks at each file given. One that is not there is skipped. For one
# that is there, every folder above it must pass the root-only check,
# or the script stops; then the file is added to planned_files.
# shellcheck disable=SC2329  # not every including script calls it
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

# Stops the watchdog job if launchd has it loaded, and waits until
# launchd no longer knows it. If launchd gives no clear answer, it stops
# the script (fail closed). Its three arguments are the sentences for
# the errors: before anything was stopped, after a stop by plist path,
# and what was left alone when the wait gave up. Sets stopped to 1 if
# it stopped a loaded job.
#
# It stops the job by its plist path only if plan_removal checked the
# folders above the plist (root would otherwise follow a path someone
# else may have pointed elsewhere) and the plist is not a symlink (which
# root would follow too); otherwise, or if that left the job loaded, by
# its label.
# shellcheck disable=SC2329  # not every including script calls it
stop_job() {
  if job_loaded_or_die "${1}"; then
    step "Stopping the watchdog (launchctl bootout, by plist path)"
    if planned "${PLIST_DST}" && [ ! -L "${PLIST_DST}" ]; then
      ${AS_ROOT:+"$AS_ROOT"} /bin/launchctl bootout system "${PLIST_DST}" || true
    fi
    if job_loaded_or_die "${2}"; then
      step "It is still loaded; stopping it by label (system/${LABEL})"
      ${AS_ROOT:+"$AS_ROOT"} /bin/launchctl bootout "system/${LABEL}" || true
    fi
    wait_until_unloaded || die_not_unloaded "${3}"
    # shellcheck disable=SC2034
    stopped=1
  fi
}

# Starts the watchdog job from the installed plist, then waits up to
# START_WAIT_SECONDS for the new job's start line in the log. Returns 1
# if launchctl bootstrap fails (the caller says what that means);
# otherwise returns 0 and sets saw_start to 1 if the start line
# appeared, 0 if it did not.
# shellcheck disable=SC2329  # not every including script calls it
start_job_and_wait_for_start_line() {
  local log_lines_before tries
  step "Starting the watchdog (launchctl bootstrap system ${PLIST_DST})"
  # Count the log's lines now, so that only lines written by the new job
  # count as its start line. (The log is kept across installs.)
  log_lines_before="$(${AS_ROOT:+"$AS_ROOT"} /usr/bin/awk 'END { print NR }' "${LOG_FILE}" 2>/dev/null)" || log_lines_before=0
  case "${log_lines_before}" in
    "" | *[!0-9]*) log_lines_before=0 ;;
  esac
  if ! ${AS_ROOT:+"$AS_ROOT"} /bin/launchctl bootstrap system "${PLIST_DST}"; then
    return 1
  fi

  step "Waiting up to ${START_WAIT_SECONDS} s for the watchdog's start line in ${LOG_FILE}"
  # shellcheck disable=SC2034
  saw_start=0
  tries="${START_WAIT_SECONDS}"
  # Probe, then sleep, START_WAIT_SECONDS times, then probe once more, so
  # a line written during the last sleep still counts.
  while true; do
    # shellcheck disable=SC2016  # $0 is awk's, not the shell's
    if ${AS_ROOT:+"$AS_ROOT"} /usr/bin/awk -v "skip=${log_lines_before}" 'NR > skip && index($0, " start ") { found = 1 } END { exit !found }' "${LOG_FILE}" 2>/dev/null; then
      # shellcheck disable=SC2034
      saw_start=1
      break
    fi
    if [ "${tries}" -le 0 ]; then
      break
    fi
    tries="$((tries - 1))"
    /bin/sleep 1
  done
  return 0
}

# Removes what earlier versions left in the old location: the
# program (OLD_BIN_DST) and the temporary name of an interrupted install
# (OLD_BIN_TMP). Neither is running: the job starts the program from
# BIN_DST. Each is removed only if it is an ordinary file (not a
# symlink) and every folder above it can be changed by root only;
# otherwise it is left where it is, with a message saying why, and the
# caller goes on. It never removes a folder and always returns 0. Sets
# old_removed to 1 if it removed anything.
#
# The folder check runs in a subshell, so that its refusal (a die) ends
# only the subshell, and its messages are not shown. That subshell runs
# in an if, where set -e is off; that is safe because every failure in
# the check path is an explicit die or exit, never a command that only
# fails.
# shellcheck disable=SC2329  # not every including script calls it
remove_old_location() {
  local path
  for path in "${OLD_BIN_DST}" "${OLD_BIN_TMP}"; do
    if ! path_exists "${path}"; then
      continue
    fi
    if [ -L "${path}" ] || [ ! -f "${path}" ]; then
      step "left ${path} in place: it is not a plain file; it is not running, so delete it yourself if you want it gone"
      continue
    fi
    if ( require_root_only_parents "${path}" ) >/dev/null 2>&1; then
      step "removing the old copy ${path}"
      ${AS_ROOT:+"$AS_ROOT"} /bin/rm -f "${path}" || true
      if ! path_exists "${path}"; then
        # shellcheck disable=SC2034
        old_removed=1
      else
        step "could not remove ${path}; it is not running, so delete it yourself if you want it gone"
      fi
    else
      step "left ${path} in place: a folder above it can be changed by users other than root; it is not running, so delete it yourself if you want it gone"
    fi
  done
  return 0
}

# Forgets the installer package's receipt, so macOS no longer lists the
# package as installed. Reading the receipt needs no root, so with no
# receipt (a source install) it returns at once, silently, and never
# asks for a password. "No receipt" from --forget itself (the receipt
# went away in between) is silent too. Any other failure is one line:
# the program is already gone, so it does not fail the uninstall. It
# always returns 0, and sets receipt_forgotten to 1 if it forgot the
# receipt.
# shellcheck disable=SC2329  # not every including script calls it
forget_receipt() {
  local out
  if ! /usr/sbin/pkgutil --pkg-info "${PKG_ID}" >/dev/null 2>&1; then
    return 0
  fi
  step "forgetting the installer receipt ${PKG_ID}"
  if
    out="$(${AS_ROOT:+"$AS_ROOT"} /usr/sbin/pkgutil --forget "${PKG_ID}" 2>&1)"
  then
    # shellcheck disable=SC2034
    receipt_forgotten=1
    return 0
  fi
  case "${out}" in
    *"No receipt for"*) return 0 ;;
  esac
  step "could not forget the installer receipt ${PKG_ID} (${out}); this is harmless, and pkgutil --forget ${PKG_ID} retries it"
  return 0
}
