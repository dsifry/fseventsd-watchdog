#!/bin/bash
#
# Builds a self-contained root-run script from a template:
#
#     scripts/assemble.sh TEMPLATE OUTPUT LAST_LINE
#
# The template has the marker pair
#
#     # shellcheck source=pkg/lib/common.sh
#     source "${COMMON_SH:?only scripts/assemble.sh can build this file}"
#
# exactly once. This replaces the pair with pkg/lib/common.sh (all but
# its first line, which must be exactly the shellcheck shell directive
# `# shellcheck shell=bash`), adds LAST_LINE at the end, and writes the
# result to OUTPUT, mode 0755.
#
# LAST_LINE must be exactly `main "$@"` (the installed helper),
# `main --package "$3"` (the uninstall package's postinstall) or
# `main "$3"` (the install package's preinstall and postinstall);
# anything else is refused. As a guard against mistakes, it also
# refuses to write a file in which a line starts with `source` or `.`.
# That guard reads only each line's first word, so it is not a proof
# that the result loads nothing at run time: the template and common.sh
# are reviewed for that.
#
# Run it as yourself: it only reads the repository and writes OUTPUT
# (through OUTPUT.tmp, then a rename). scripts/install.sh and
# scripts/build-pkg.sh call it.

set -euo pipefail
unset CDPATH

die() {
  printf 'assemble.sh: %s\n' "${1}" >&2
  exit 1
}

if [ "${EUID}" -eq 0 ]; then
  die "do not run this as root; it only builds files, as yourself"
fi
if [ "$#" -ne 3 ]; then
  die "usage: scripts/assemble.sh TEMPLATE OUTPUT LAST_LINE"
fi

readonly TEMPLATE="${1}"
readonly OUTPUT="${2}"
readonly LAST_LINE="${3}"
readonly TMP="${OUTPUT}.tmp"
readonly MARKER_DIRECTIVE='# shellcheck source=pkg/lib/common.sh'
# shellcheck disable=SC2016  # the marker is text, not an expansion
readonly MARKER_SOURCE='source "${COMMON_SH:?only scripts/assemble.sh can build this file}"'

# common.sh is found from this script's own location.
script_path="${BASH_SOURCE[0]}"
case "${script_path}" in
  */*) script_dir="${script_path%/*}" ;;
  *) script_dir="." ;;
esac
readonly COMMON="${script_dir}/../pkg/lib/common.sh"

if [ -z "${OUTPUT}" ]; then
  die "OUTPUT must not be empty"
fi
# Only the three main calls; the last line is never a place to add code.
# shellcheck disable=SC2016  # the allowed lines are text, not expansions
case "${LAST_LINE}" in
  'main "$@"' | 'main --package "$3"' | 'main "$3"') ;;
  *) die 'LAST_LINE must be exactly main "$@", main --package "$3" or main "$3"' ;;
esac
if [ ! -f "${TEMPLATE}" ]; then
  die "${TEMPLATE} is missing or is not an ordinary file"
fi
if [ ! -f "${COMMON}" ]; then
  die "${COMMON} is missing or is not an ordinary file"
fi
if [ -d "${OUTPUT}" ]; then
  die "${OUTPUT} is a directory"
fi

# Reads a file into the array `lines`, one element per line (a last
# line without a newline included).
read_lines() {
  lines=()
  local line
  while IFS= read -r line || [ -n "${line}" ]; do
    lines+=("${line}")
  done <"${1}"
}

read_lines "${TEMPLATE}"
template=()
count="${#lines[@]}"
i=0
while [ "${i}" -lt "${count}" ]; do
  template+=("${lines[${i}]}")
  i="$((i + 1))"
done

# The marker pair: each line exactly once, the source line right after
# the directive.
directives=0
sources=0
marker=-1
i=0
while [ "${i}" -lt "${count}" ]; do
  if [ "${template[${i}]}" = "${MARKER_DIRECTIVE}" ]; then
    directives="$((directives + 1))"
    marker="${i}"
  fi
  if [ "${template[${i}]}" = "${MARKER_SOURCE}" ]; then
    sources="$((sources + 1))"
  fi
  i="$((i + 1))"
done
if [ "${directives}" -ne 1 ] || [ "${sources}" -ne 1 ]; then
  die "${TEMPLATE} must have the common.sh marker pair exactly once (found ${directives} directive and ${sources} source lines)"
fi
if [ "$((marker + 1))" -ge "${count}" ] || [ "${template[$((marker + 1))]}" != "${MARKER_SOURCE}" ]; then
  die "${TEMPLATE}: the common.sh marker's source line must come right after its shellcheck line"
fi

read_lines "${COMMON}"
common_count="${#lines[@]}"
# The line dropped from common.sh must be the shell directive and
# nothing else, so no code is lost with it.
if [ "${common_count}" -eq 0 ] || [ "${lines[0]}" != "# shellcheck shell=bash" ]; then
  die "${COMMON}: its first line must be exactly # shellcheck shell=bash"
fi

# Writes one line of the result, unless it would load a file at run
# time.
emit() {
  local trimmed="${1}"
  while :; do
    case "${trimmed}" in
      [[:space:]]*) trimmed="${trimmed:1}" ;;
      *) break ;;
    esac
  done
  case "${trimmed}" in
    "source" | "source "* | "." | ". "*)
      /bin/rm -f "${TMP}"
      die "refusing to build ${OUTPUT}: a line would load a file at run time: ${1}"
      ;;
  esac
  printf '%s\n' "${1}" >&3
}

/bin/rm -f "${TMP}"
set -o noclobber
exec 3>"${TMP}"
set +o noclobber
i=0
while [ "${i}" -lt "${count}" ]; do
  if [ "${i}" -eq "${marker}" ]; then
    j=1
    while [ "${j}" -lt "${common_count}" ]; do
      emit "${lines[${j}]}"
      j="$((j + 1))"
    done
    i="$((i + 2))"
    continue
  fi
  emit "${template[${i}]}"
  i="$((i + 1))"
done
emit "${LAST_LINE}"
exec 3>&-

/bin/chmod 0755 "${TMP}"
/bin/mv -f "${TMP}" "${OUTPUT}"
