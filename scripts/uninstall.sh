#!/bin/bash
#
# Removes fseventsd-watchdog.
#
# Run it yourself, from Terminal. It finds the repository from its own
# location, so run this copy, the one in the repository's scripts
# folder (not a copy or a link to it elsewhere):
#
#     ./scripts/uninstall.sh
#
# It stops the launchd job and removes the program, the uninstall
# helper and the launchd plist, and makes macOS forget the installer
# package's receipt if there is one. It also removes a copy that an
# earlier version installed in the old location, if that is safe (see
# remove_old_location in pkg/lib/common.sh). It keeps the log file and
# tells you where it is. It also leaves the watchdog's lock folder in
# /var/run alone (see the end of this script for why). Safe to run
# again: anything already gone is skipped.
#
# Before it stops or removes anything, it checks that only root can
# change the folders the files are in, as the installer does. Root
# deletes by path; in a folder that someone else can change, that path
# could have been pointed at another file.
#
# The shared steps are in pkg/lib/common.sh: checking folders (which
# needs no root), and stopping the job and removing the old copy (which
# do). They are shared with the installer; this script loads that file
# from the repository it is in, found from the script's own location.

set -euo pipefail
unset CDPATH

# How require_root_only_dir ends each of its refusals. It is true
# because every folder is checked before anything is stopped or removed.
readonly REFUSAL="nothing was stopped or removed"
# How an error asks you to try again.
readonly AGAIN="run this again"
# The prefix of every command in pkg/lib/common.sh that needs root.
readonly AS_ROOT="/usr/bin/sudo"

# Prints a step heading.
step() {
  printf '\n==> %s\n' "${1}"
}

# Prints an error and stops the script.
die() {
  printf 'ERROR: %s\n' "${1}" >&2
  exit 1
}

# Stops the script when the job could not be shown to be stopped. Here
# that is an ordinary error.
fail_closed() {
  die "${1}"
}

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

# Refuse unless the file running is REPO_DIR/scripts/uninstall.sh and
# REPO_DIR/pkg/lib/common.sh is there. A copy of this script (or a link
# to it) elsewhere is refused, unless it sits in a scripts/ folder beside
# a pkg/lib/common.sh: then it loads that common.sh, its own folder's.
# BASH_SOURCE may be relative to the folder the user ran this from; cd
# above set OLDPWD to that folder.
case "${BASH_SOURCE[0]}" in
  /*) running_script="${BASH_SOURCE[0]}" ;;
  *) running_script="${OLDPWD}/${BASH_SOURCE[0]}" ;;
esac
[ "${REPO_DIR}/scripts/uninstall.sh" -ef "${running_script}" ] && [ -f "${REPO_DIR}/pkg/lib/common.sh" ] || die "run this from the fseventsd-watchdog repository (scripts/uninstall.sh)"

# The constants and the steps that need root.
# shellcheck source=pkg/lib/common.sh
source "${REPO_DIR}/pkg/lib/common.sh"

# Which of the files are there: the program, the launchd plist, the
# temporary names a failed install could have left behind, and the
# uninstall helper (last, as the helper removes itself last). Not the
# log.
# The folders above each one found are checked now, before anything is
# stopped or removed, so a refusal leaves everything as it was. This
# needs no password.
step "Checking that only root can change the folders the installed files are in"
plan_removal "${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}" "${HELPER_DST}"
printf 'ok\n'

removed=0

stop_job "Nothing was changed." "The watchdog may have been stopped just now; no files were removed." "no files were removed"
if [ "${stopped}" -eq 1 ]; then removed=1; fi

# Only the files found above are removed. A file that has appeared since
# then is left alone (the folders above it were not checked); running
# this again takes care of it.
for path in "${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}" "${HELPER_DST}"; do
  if planned "${path}"; then
    step "Removing ${path}"
    /usr/bin/sudo /bin/rm -f "${path}"
    if path_exists "${path}"; then
      die "${path} is still there"
    fi
    removed=1
  fi
done

# The old location is never in the plan above: a folder there that
# others can change must not stop the uninstall. remove_old_location
# checks it on its own, and leaves an old copy it cannot safely remove.
remove_old_location
if [ "${old_removed}" -eq 1 ]; then removed=1; fi

# If the installer package put the files here, macOS keeps a receipt
# for it; forget it, so nothing says the watchdog is still installed.
# With no receipt this does nothing and asks for no password.
forget_receipt

# Says what was done and what was kept. Nothing removed is "not
# installed" only if no old copy was left in place and no receipt was
# forgotten.
print_summary() {
  step "Summary"
  if [ "${removed}" -eq 1 ]; then
    printf 'fseventsd-watchdog is uninstalled.\n'
  elif [ "${receipt_forgotten}" -eq 1 ]; then
    printf 'Forgot the installer receipt.\n'
  elif path_exists "${OLD_BIN_DST}" || path_exists "${OLD_BIN_TMP}"; then
    # remove_old_location has said why it left the old copy.
    printf 'Nothing removed.\n'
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
}
print_summary
exit 0
