#!/bin/bash -p
set -euo pipefail
PATH=/usr/bin:/bin:/usr/sbin:/sbin
IFS=$' \t\n'
umask 022
unset CDPATH
#
# The install package's postinstall. macOS Installer runs it as root,
# with no terminal, after it wrote the payload; anything printed goes to
# the Installer log.
#
# This is a template: scripts/assemble.sh builds the package script from
# it by putting pkg/lib/common.sh in place of the source line below and
# adding the last line `main "$3"` (Installer gives the target volume as
# $3). It loads no other file and runs only the installed program's
# --check. It uses only the target volume, and only to compare it with
# "/"; every path is a constant from common.sh.
#
# It starts the watchdog and fails only if macOS does not start it. A
# missing start line or a failed health check is only a warning: the
# watchdog is installed and running by then, and Installer has no
# warning state, so failing would wrongly say nothing was installed.
# Last, it removes an old copy from where earlier versions installed the
# program, if that is safe.

# How require_root_only_dir ends each refusal. Only remove_old_location
# checks folders here, in a subshell whose messages are not shown, so
# this text is never printed; it is true all the same.
readonly REFUSAL="the watchdog is installed and running, and this old file was left alone; see https://dsifry.github.io/fseventsd-watchdog/#install-failed"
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

# Stops the script when the job could not be shown to be stopped. The
# postinstall never stops the job; common.sh expects every including
# script to define this.
# shellcheck disable=SC2329  # only common.sh's stop_job path calls it
fail_closed() {
  printf 'fseventsd-watchdog: could not tell whether the running watchdog stopped; restart the Mac and %s.\n' "${AGAIN}" >&2
  exit 1
}

# The constants and the shared steps.
# shellcheck source=pkg/lib/common.sh
source "${COMMON_SH:?only scripts/assemble.sh can build this file}"

# The volume Installer named comes first (the preinstall has already
# refused any other; this is defence in depth). The health check runs
# the installed program by its constant path with a clean environment,
# and its output goes to the Installer log, prefixed.
main() {
  if [ "${1}" != "/" ]; then
    die "this package installs only on the startup disk; open it again and install on the startup disk."
  fi
  start_job_and_wait_for_start_line || die "macOS did not start the watchdog. If you turned it off in System Settings > General > Login Items & Extensions, turn it on and open this installer again."
  if [ "${saw_start}" -eq 0 ]; then
    step "warning: no start line appeared in ${LOG_FILE} within ${START_WAIT_SECONDS} s; it may only be slow, so check it in a minute as https://dsifry.github.io/fseventsd-watchdog/#check shows."
  fi
  # shellcheck disable=SC2016  # $0 is awk's, not the shell's
  if ! /usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin "${BIN_DST}" --check 2>&1 | /usr/bin/awk '{ print "fseventsd-watchdog: check: " $0 }'; then
    step "warning: the health check did not say OK; the watchdog is installed and running, so see https://dsifry.github.io/fseventsd-watchdog/#check for what to do."
  fi
  remove_old_location
  exit 0
}
