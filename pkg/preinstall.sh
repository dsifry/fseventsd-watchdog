#!/bin/bash -p
set -euo pipefail
PATH=/usr/bin:/bin:/usr/sbin:/sbin
IFS=$' \t\n'
umask 022
unset CDPATH
#
# The install package's preinstall. macOS Installer runs it as root,
# with no terminal, before it writes the payload; anything printed goes
# to the Installer log. Exiting non-zero stops the install with nothing
# written.
#
# This is a template: scripts/assemble.sh builds the package script from
# it by putting pkg/lib/common.sh in place of the source line below and
# adding the last line `main "$3"` (Installer gives the target volume as
# $3). It never runs or loads another file. It uses only the target
# volume, and only to compare it with "/"; every path is a constant from
# common.sh.
#
# It checks that only root can change the folders the files go into and
# that nothing but ordinary files sits where they go, then stops a
# running watchdog, so that the payload replaces files no job is using.

# How require_root_only_dir ends each refusal. It is true because the
# folders are checked before anything is stopped or written.
readonly REFUSAL="it is not safe to install there; see https://dsifry.github.io/fseventsd-watchdog/#install-failed"
# How an error asks the user to try again.
readonly AGAIN="open the installer again"
# This runs as root, so commands that need root need no prefix.
readonly AS_ROOT=""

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
# been written at that point, but the watchdog may be stopped.
fail_closed() {
  printf 'fseventsd-watchdog: could not tell whether the running watchdog stopped; restart the Mac and %s.\n' "${AGAIN}" >&2
  exit 1
}

# The constants and the shared steps.
# shellcheck source=pkg/lib/common.sh
source "${COMMON_SH:?only scripts/assemble.sh can build this file}"

# Stops the script unless only root can change the folders the payload
# goes into, and nothing but an ordinary file (or nothing) is at each
# destination. A missing PrivilegedHelperTools is not checked: Installer
# creates it, root-owned, from the payload. Then plans the plist, so
# that stop_job may boot the job out by its path.
check_destinations() {
  require_root_only_dir "/"
  require_root_only_dir "/Library"
  if path_exists "${BIN_DIR}"; then
    require_root_only_dir "${BIN_DIR}"
  fi
  require_root_only_dir "${PLIST_DIR}"
  require_file_or_absent "${BIN_DST}"
  require_file_or_absent "${HELPER_DST}"
  require_file_or_absent "${PLIST_DST}"
  plan_removal "${PLIST_DST}"
}

# The volume Installer named comes first; nothing is checked, stopped or
# written for any volume but the startup disk.
main() {
  if [ "${1}" != "/" ]; then
    die "this package installs only on the startup disk; open it again and install on the startup disk."
  fi
  check_destinations
  # fail_closed ignores these sentences; they say what was left alone.
  stop_job "The installed watchdog was not stopped and no files were replaced." "The installed watchdog may have been stopped just now; no files were replaced." "no files were replaced"
}
