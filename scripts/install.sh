#!/bin/bash
#
# Installs fseventsd-watchdog as a root LaunchDaemon.
#
# Run it yourself, from Terminal, inside this repository:
#
#     ./scripts/install.sh
#
# It builds the program and the uninstall helper as you, and only then
# asks for your password so that root can put three files in place and
# start the job. (Before the build it makes sudo forget any password it
# still remembers, so that nothing in the build can use it.)
#
#     /Library/PrivilegedHelperTools/fseventsd-watchdog        (the program)
#     /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall
#                                                              (the uninstaller)
#     /Library/LaunchDaemons/local.fseventsd-watchdog.plist    (the launchd job)
#
# Safe to run again: it stops the installed copy, replaces it and starts
# the new one. Once the new one is started, it removes a copy that an
# earlier version installed in the old location, if that is safe (see
# remove_old_location in pkg/lib/common.sh). To remove everything, run
# sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall (or
# ./scripts/uninstall.sh).
#
# Every system tool is called by its absolute path, so nothing in your
# PATH can stand in for it. The one exception is cargo, which lives in
# your home directory and only ever runs as you.
#
# The shared steps are in pkg/lib/common.sh: checking folders (which
# needs no root), and stopping and starting the job and removing the old
# copy (which do). They are shared with the uninstaller and the
# installer package; this script loads that file from the repository.

set -euo pipefail
unset CDPATH

# How require_root_only_dir ends each of its refusals.
readonly REFUSAL="refusing to install"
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

# Stops the script when the old job could not be shown to be stopped.
# Here that is an ordinary error.
fail_closed() {
  die "${1}"
}

# Set to 1 from just before the old watchdog is stopped until the new
# one is started and its start line waited for.
changing=0

# Runs when the script ends, also after Control-C. If it stopped
# part-way through the change, it asks launchd and says plainly whether
# a watchdog is running, or that it could not find out. It only prints:
# it never stops the script a second time. The command it suggests for
# finding out is the program's health check if the program is there,
# and otherwise launchd's own answer (which needs no sudo). (shellcheck
# cannot see that the trap below calls it.)
# shellcheck disable=SC2329
on_exit() {
  local code="$?"
  local look
  if [ "${code}" -ne 0 ] && [ "${changing}" -eq 1 ]; then
    if path_exists "${BIN_DST}"; then
      look="sudo ${BIN_DST} --check"
    else
      look="/bin/launchctl print system/${LABEL}"
    fi
    query_job
    case "${job_state}" in
      loaded)
        printf '\nThe install did not finish. launchd still has a watchdog job loaded.\n' >&2
        printf 'If it was being stopped, it can be gone within a minute, so check: %s\n' "${look}" >&2
        printf 'To finish the install, run ./scripts/install.sh again.\n' >&2
        ;;
      absent)
        printf '\nThe watchdog is NOT running.\nFix the problem above and run ./scripts/install.sh again.\n' >&2
        ;;
      *)
        printf '\nThe install did not finish, and it could not tell whether a watchdog is running\n' >&2
        printf '(/bin/launchctl print system/%s failed with status %s).\n' "${LABEL}" "${launchctl_status}" >&2
        printf 'To find out, run: %s\n' "${look}" >&2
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
# The uninstall helper, assembled from pkg/uninstall-helper.sh by
# scripts/assemble.sh, which inlines common.sh, so it sources no other
# file.
readonly HELPER_BUILT="${REPO_DIR}/target/pkg/fseventsd-watchdog-uninstall"

[ -f "${REPO_DIR}/Cargo.toml" ] || die "${REPO_DIR} does not look like the fseventsd-watchdog repository"

# The constants and the steps that need root.
# shellcheck source=pkg/lib/common.sh
source "${REPO_DIR}/pkg/lib/common.sh"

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

# assemble.sh writes the helper through a temporary name and a rename,
# so the file found there afterwards comes from this run.
step "Assembling the uninstall helper as you (scripts/assemble.sh)"
/bin/mkdir -p "${REPO_DIR}/target/pkg"
"${REPO_DIR}/scripts/assemble.sh" "${REPO_DIR}/pkg/uninstall-helper.sh" "${HELPER_BUILT}" 'main "$@"'
require_plain_file "${HELPER_BUILT}"

# The folder for the program may not exist yet. It is checked here if
# it is there (a symlink counts as there, and is refused); if it is
# missing, root creates it further down and it is checked then. A
# missing folder cannot have been put there by someone else in the
# meantime: the folder above it (/Library) has just been shown to be
# changeable by root only.
step "Checking that only root can change the install directories"
for dir in "/" "/Library" "${PLIST_DIR}"; do
  require_root_only_dir "${dir}"
done
if [ -e "${BIN_DIR}" ] || [ -L "${BIN_DIR}" ]; then
  require_root_only_dir "${BIN_DIR}"
fi
require_file_or_absent "${BIN_DST}"
require_file_or_absent "${PLIST_DST}"
require_file_or_absent "${HELPER_DST}"
printf 'ok\n'

# --- From here on, root is needed --------------------------------------

step "Asking for your password (sudo), to install as root"
/usr/bin/sudo -v || die "sudo did not accept the password; nothing was changed"

# macOS's own mode for this folder is 1755 (the sticky bit: only a
# file's owner can remove it). The check reads it as 755.
if [ ! -e "${BIN_DIR}" ]; then
  step "Creating ${BIN_DIR} (root:wheel, mode 1755)"
  /usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 1755 "${BIN_DIR}"
fi
require_root_only_dir "${BIN_DIR}"

# The old job is stopped by its plist path only if the plist is listed
# here, which needs every folder above it to pass the check. (Those
# folders were checked above; this lists the plist if it is there.)
plan_removal "${PLIST_DST}"

# From here until the new job is started, a failure (or Control-C, for
# example while waiting for the old job to stop) ends with a plain
# statement of whether a watchdog is running. If launchd gives no clear
# answer about the old job, nothing is stopped or replaced.
changing=1
stop_job "The installed watchdog was not stopped and no files were replaced." "The installed watchdog may have been stopped just now; no files were replaced." "no files were replaced"

# Copy to a temporary name first, then rename. The rename swaps the
# whole file in one step and gives it a new identity on disk; macOS can
# kill a program whose file was overwritten in place. Each source is
# checked once more right before root copies it.
step "Installing ${BIN_DST} (root:wheel, mode 0755)"
/usr/bin/sudo /bin/rm -f "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}"
require_plain_file "${BUILT}"
/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0755 "${BUILT}" "${BIN_TMP}"
/usr/bin/sudo /bin/mv -f "${BIN_TMP}" "${BIN_DST}"

step "Installing ${HELPER_DST} (root:wheel, mode 0755)"
require_plain_file "${HELPER_BUILT}"
/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0755 "${HELPER_BUILT}" "${HELPER_TMP}"
/usr/bin/sudo /bin/mv -f "${HELPER_TMP}" "${HELPER_DST}"

step "Installing ${PLIST_DST} (root:wheel, mode 0644)"
require_plain_file "${PLIST_SRC}"
/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0644 "${PLIST_SRC}" "${PLIST_TMP}"
/usr/bin/sudo /bin/mv -f "${PLIST_TMP}" "${PLIST_DST}"

# Starts the new job and waits for its start line. Until it is up, a
# failure still ends with the plain statement from on_exit.
start_job_and_wait_for_start_line || die "launchctl bootstrap failed. If macOS showed a Background Items notice, check that the item is turned on in System Settings > General > Login Items & Extensions"
changing=0

if [ "${saw_start}" -eq 1 ]; then
  printf 'started\n'
else
  printf 'no start line appeared within %s s\n' "${START_WAIT_SECONDS}"
fi

# The new job runs the program from BIN_DIR. A copy an earlier version
# installed in the old location is not running; remove it if that is
# safe, or say why it was left.
remove_old_location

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
printf 'Uninstall:    sudo %s   (or %s/scripts/uninstall.sh)\n' "${HELPER_DST}" "${REPO_DIR}"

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
