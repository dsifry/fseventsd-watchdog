#!/bin/bash -p
set -euo pipefail
PATH=/usr/bin:/bin:/usr/sbin:/sbin
IFS=$' \t\n'
umask 022
unset CDPATH
#
# Removes fseventsd-watchdog. It runs as root.
#
# This is a template: scripts/assemble.sh builds two files from it by
# putting pkg/lib/common.sh in place of the source line below and adding
# a last line.
#
#   - The installed helper,
#     /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall,
#     ends in `main "$@"`. Run it from Terminal with sudo and no options.
#   - The uninstall package's postinstall ends in `main --package "$3"`.
#     Installer gives it the target volume as $3.
#
# Both are this same body, so neither ever runs or loads another file:
# the uninstall package works on a Mac that never had the helper. The
# mode comes only from the arguments, never from the script's own name
# or location or the environment.
#
# It stops the launchd job, removes the program, the launchd plist, any
# temporary files an interrupted install left, and this helper (last),
# removes an old copy from where earlier versions installed the program
# if that is safe, and forgets the installer's receipt. It keeps the log
# and the lock folder, and says why.

# How require_root_only_dir ends each refusal. It is true because every
# folder is checked before anything is stopped or removed.
readonly REFUSAL="nothing was stopped or removed; see https://dsifry.github.io/fseventsd-watchdog/#uninstall for what to do"
# How an error asks the user to try again. Not readonly: choose_mode
# changes it for the uninstall package.
AGAIN="run it again"
# This runs as root, so commands that need root need no prefix.
readonly AS_ROOT=""

# "terminal" or "package", and the volume Installer named; choose_mode
# sets them.
mode=""
volume=""

# Prints a step heading.
step() {
  printf 'fseventsd-watchdog: %s\n' "${1}"
}

# Prints an error and stops the script.
die() {
  printf 'fseventsd-watchdog: %s\n' "${1}" >&2
  exit 1
}

# Stops the script when the job could not be shown to be stopped
# (launchd gave no clear answer, or the job stayed loaded). Nothing has
# been removed at that point.
fail_closed() {
  printf 'fseventsd-watchdog: could not tell whether the running watchdog stopped; restart the Mac and %s.\n' "${AGAIN}" >&2
  exit 1
}

# The constants and the shared steps.
# shellcheck source=pkg/lib/common.sh
source "${COMMON_SH:?only scripts/assemble.sh can build this file}"

# Sets mode (and volume) from the arguments: none for the Terminal
# helper, or exactly `--package <volume>` for the uninstall package.
# Anything else stops the script with status 2.
choose_mode() {
  if [ "$#" -eq 0 ]; then
    mode="terminal"
    return 0
  fi
  if [ "$#" -eq 2 ] && [ "${1}" = "--package" ]; then
    mode="package"
    volume="${2}"
    AGAIN="open the uninstaller again"
    return 0
  fi
  printf 'fseventsd-watchdog: unknown option %s; run it with no options.\n' "${1}" >&2
  exit 2
}

# Stops the script unless it runs as root.
require_euid_0() {
  if [ "${EUID}" -ne 0 ]; then
    die "run this with sudo, for example \`sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall\`."
  fi
}

# Checks, stops, removes and reports. The folders above every file
# found are checked before anything is stopped or removed, so a refusal
# leaves everything as it was.
uninstall_everything() {
  local path removed_any=0
  step "checking that only root can change the folders the installed files are in"
  plan_removal "${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}" "${HELPER_DST}"

  stop_job "Nothing was changed." "The watchdog may have been stopped just now; no files were removed." "no files were removed"

  # Only the files found above are removed, this helper last. A file
  # that has appeared since then is left alone (the folders above it
  # were not checked); running this again takes care of it. Removing
  # this helper while it runs is safe: bash keeps reading the file it
  # has open, and the unlink only removes the name.
  for path in "${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}" "${HELPER_DST}"; do
    if planned "${path}"; then
      step "removing ${path}"
      ${AS_ROOT:+"$AS_ROOT"} /bin/rm -f "${path}" || true
      if path_exists "${path}"; then
        die "${path} is still there after removing it; restart the Mac and ${AGAIN}, or see https://dsifry.github.io/fseventsd-watchdog/#uninstall"
      fi
      removed_any=1
    fi
  done

  # The old location is never in the plan above: a folder there that
  # others can change must not stop the uninstall (decision 13 A).
  remove_old_location

  forget_receipt

  if [ "${stopped}" -eq 1 ]; then
    step "stopped the running watchdog"
  fi
  for path in "${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}" "${HELPER_DST}"; do
    if planned "${path}"; then
      step "removed ${path}"
    fi
  done
  # Nothing stopped or removed: say what was done, if anything, and
  # claim "not installed" only if no old copy was left in place
  # (remove_old_location has said why it left one).
  if [ "${stopped}" -eq 0 ] && [ "${removed_any}" -eq 0 ] && [ "${old_removed}" -eq 0 ]; then
    if [ "${receipt_forgotten}" -eq 1 ]; then
      step "forgot the installer receipt"
    elif path_exists "${OLD_BIN_DST}" || path_exists "${OLD_BIN_TMP}"; then
      step "nothing removed"
    else
      step "nothing to remove: fseventsd-watchdog is not installed"
    fi
  fi
  if path_exists "${LOG_FILE}"; then
    step "kept the log ${LOG_FILE}: delete it yourself if you no longer want it"
  fi
  # The lock folder is kept on purpose: a watchdog started by hand is not
  # a launchd job, so the steps above do not stop it, and it keeps its
  # lock file open. Deleting the file would let a new install take a
  # second lock and run a second watchdog. See scripts/uninstall.sh.
  if path_exists "${LOCK_DIR}"; then
    step "kept the lock folder ${LOCK_DIR}: macOS clears it at the next restart, and it does not get in the way of installing again"
  fi
}

main() {
  choose_mode "$@"
  require_euid_0
  if [ "${mode}" = "package" ] && [ "${volume}" != "/" ]; then
    die "this package removes fseventsd-watchdog only from the startup disk; open it again and choose the startup disk."
  fi
  uninstall_everything
}
