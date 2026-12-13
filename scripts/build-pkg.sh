#!/bin/bash
#
# Builds the install and uninstall packages:
#
#     scripts/build-pkg.sh VERSION BINARY [OUTDIR] [INSTALLER_IDENTITY]
#
# VERSION is MAJOR.MINOR.PATCH (for example 0.2.0). BINARY is the
# universal fseventsd-watchdog binary, a plain file (not a symlink),
# already signed if it is to be shipped: this script never signs it.
# OUTDIR defaults to dist (relative to the current folder). It receives
# fseventsd-watchdog.pkg and Uninstall-fseventsd-watchdog.pkg.
#
# With INSTALLER_IDENTITY (a "Developer ID Installer" identity name in
# the keychain), both packages are signed with a timestamp, and the
# build fails if productbuild warns that it was unable to build the
# certificate chain to a self-signed root (a package signed after that
# warning has been rejected by macOS after notarization). Without it,
# the packages are unsigned, which is what the tests build. An empty
# INSTALLER_IDENTITY is an error, not a request for unsigned packages.
#
# Run it as yourself. It only reads the repository and BINARY, works in
# a temporary folder that it removes, and writes the two packages. It
# never installs or opens a package.

set -euo pipefail
unset CDPATH

die() {
  printf 'build-pkg.sh: %s\n' "${1}" >&2
  exit 1
}

if [ "${EUID}" -eq 0 ]; then
  die "do not run this as root; it only builds packages, as yourself"
fi
if [ "$#" -lt 2 ] || [ "$#" -gt 4 ]; then
  die "usage: scripts/build-pkg.sh VERSION BINARY [OUTDIR] [INSTALLER_IDENTITY]"
fi
# An empty fourth argument is an unset identity variable, not a request
# for unsigned packages.
if [ "$#" -eq 4 ] && [ -z "${4}" ]; then
  die "INSTALLER_IDENTITY is empty; give a Developer ID Installer identity name, or leave the argument out to build unsigned packages"
fi

# The install package's identifier; it must equal PKG_ID in
# pkg/lib/common.sh (tests/pkg_build.rs checks that).
readonly PKG_ID="io.github.dsifry.fseventsd-watchdog"

version="${1}"
binary="${2}"
out_dir="${3:-dist}"
identity="${4:-}"
readonly version binary out_dir identity

if ! [[ "${version}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  die "VERSION must look like 1.2.3, not ${version}"
fi
if [ -L "${binary}" ] || [ ! -f "${binary}" ]; then
  die "${binary} is missing, a symlink, or not an ordinary file"
fi

# The repository is found from this script's own location.
script_path="${BASH_SOURCE[0]}"
case "${script_path}" in
  */*) script_dir="${script_path%/*}" ;;
  *) script_dir="." ;;
esac
readonly REPO="${script_dir}/.."
readonly ASSEMBLE="${script_dir}/assemble.sh"

work="$(/usr/bin/mktemp -d)"
readonly work
trap '/bin/rm -rf "${work}"' EXIT

# The payload, staged with the exact modes Installer should leave on
# disk (pkgbuild --ownership recommended records root:wheel). The
# staging root maps to / and is pinned at 0755.
readonly STAGING="${work}/root"
readonly HELPER_TOOLS="${STAGING}/Library/PrivilegedHelperTools"
readonly DAEMONS="${STAGING}/Library/LaunchDaemons"
/usr/bin/install -d -m 0755 "${STAGING}"
/bin/chmod 0755 "${STAGING}"
/usr/bin/install -d -m 0755 "${STAGING}/Library"
/usr/bin/install -d -m 0755 "${DAEMONS}"
/usr/bin/install -d -m 1755 "${HELPER_TOOLS}"
/usr/bin/install -m 0755 "${binary}" "${HELPER_TOOLS}/fseventsd-watchdog"
# shellcheck disable=SC2016  # the last lines are text, not expansions
"${ASSEMBLE}" "${REPO}/pkg/uninstall-helper.sh" \
  "${HELPER_TOOLS}/fseventsd-watchdog-uninstall" 'main "$@"'
/usr/bin/install -m 0644 "${REPO}/launchd/local.fseventsd-watchdog.plist" \
  "${DAEMONS}/local.fseventsd-watchdog.plist"

# The packages' scripts, each self-contained.
readonly SCRIPTS="${work}/scripts"
readonly UNINSTALL_SCRIPTS="${work}/uninstall-scripts"
/usr/bin/install -d -m 0755 "${SCRIPTS}" "${UNINSTALL_SCRIPTS}"
# shellcheck disable=SC2016  # the last lines are text, not expansions
"${ASSEMBLE}" "${REPO}/pkg/preinstall.sh" "${SCRIPTS}/preinstall" 'main "$3"'
# shellcheck disable=SC2016  # the last lines are text, not expansions
"${ASSEMBLE}" "${REPO}/pkg/postinstall.sh" "${SCRIPTS}/postinstall" 'main "$3"'
# shellcheck disable=SC2016  # the last lines are text, not expansions
"${ASSEMBLE}" "${REPO}/pkg/uninstall-helper.sh" "${UNINSTALL_SCRIPTS}/postinstall" \
  'main --package "$3"'

# The component packages, found by productbuild through --package-path.
readonly COMPONENTS="${work}/components"
/usr/bin/install -d -m 0755 "${COMPONENTS}"
/usr/bin/pkgbuild --root "${STAGING}" --ownership recommended --install-location / \
  --identifier "${PKG_ID}" --version "${version}" --scripts "${SCRIPTS}" \
  "${COMPONENTS}/component.pkg"
/usr/bin/pkgbuild --nopayload --scripts "${UNINSTALL_SCRIPTS}" \
  --identifier "${PKG_ID}.uninstall" --version "${version}" \
  "${COMPONENTS}/uninstall-component.pkg"

# The Distribution files, with the version in place of @VERSION@.
/usr/bin/sed "s/@VERSION@/${version}/g" "${REPO}/pkg/distribution.xml" \
  >"${work}/distribution.xml"
/usr/bin/sed "s/@VERSION@/${version}/g" "${REPO}/pkg/uninstall-distribution.xml" \
  >"${work}/uninstall-distribution.xml"

# Builds one product archive into the work folder:
# product DISTRIBUTION RESOURCES OUTPUT
product() {
  local args=(--distribution "${1}" --resources "${2}" --package-path "${COMPONENTS}")
  if [ -z "${identity}" ]; then
    /usr/bin/productbuild "${args[@]}" "${3}"
    return
  fi
  local out
  if ! out="$(/usr/bin/productbuild "${args[@]}" --sign "${identity}" --timestamp "${3}" 2>&1)"; then
    printf '%s\n' "${out}"
    die "productbuild failed for ${3##*/}"
  fi
  printf '%s\n' "${out}"
  if /usr/bin/grep -qF 'unable to build chain to self-signed root' <<<"${out}"; then
    die "productbuild could not build the certificate chain for ${3##*/}; install the intermediate certificate and build again"
  fi
}

readonly BUILT="${work}/built"
/usr/bin/install -d -m 0755 "${BUILT}"
product "${work}/distribution.xml" "${REPO}/pkg/resources" "${BUILT}/fseventsd-watchdog.pkg"
product "${work}/uninstall-distribution.xml" "${REPO}/pkg/uninstall-resources" \
  "${BUILT}/Uninstall-fseventsd-watchdog.pkg"

# Both packages built: only now is the output folder touched.
/bin/mkdir -p "${out_dir}"
/bin/mv -f "${BUILT}/fseventsd-watchdog.pkg" "${out_dir}/fseventsd-watchdog.pkg"
/bin/mv -f "${BUILT}/Uninstall-fseventsd-watchdog.pkg" "${out_dir}/Uninstall-fseventsd-watchdog.pkg"
printf 'build-pkg.sh: built %s and %s\n' \
  "${out_dir}/fseventsd-watchdog.pkg" "${out_dir}/Uninstall-fseventsd-watchdog.pkg"
