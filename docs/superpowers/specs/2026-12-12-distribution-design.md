# fseventsd-watchdog distribution: signed installer package and project page

Date: 2026-12-12. Parent epic: `fseventsd-watchdog-oxk`; task `oxk.74`. Builds on
`docs/superpowers/specs/2026-12-09-fseventsd-watchdog-design.md` (the "watchdog spec").

## Intent

The watchdog (merged in PR #2) installs only from source: clone the repo, have Rust, run
`scripts/install.sh` from Terminal. The user wants other Mac users to get it as easily as any Mac
app: "we need to build an installer for this so other mac users can easily install this", and
"a github.io site with clear problem/benefit, links to the source code, and a free
download/installer". The user's own first install failed because `cargo` was not on the PATH
(`oxk.76`), which is the friction this removes.

The fseventsd leak is real and public: Apple Developer Forums thread 849819 has reports on
macOS 15.7.9, 26.7.1 and 27.0.1 and an Apple engineer's reply "there are definitely bugs here";
Hixie's and talkstream's write-ups report tens of GB (up to 103 GB) and pinned CPU.

## Goals

- D-G1. A Mac user with no developer tools downloads one file, opens it, enters an admin password,
  and the watchdog is installed and running.
- D-G2. The file is signed with the user's Developer ID and notarized, so Gatekeeper opens it
  without warnings.
- D-G3. CI builds, signs, notarizes and attaches the installer to a GitHub release; nobody builds a
  release by hand.
- D-G4. Uninstalling is as easy as installing.
- D-G5. A public page explains the problem and benefit honestly, links to the source, and offers
  the free download.
- D-G6. Source installs and package installs put files in the same places, so either route
  upgrades the other.

## Non-goals

- Auto-update or any network access by the watchdog (it has none; README "What it does").
- A Mac app, menu-bar UI, or `SMAppService` registration.
- Homebrew formula/cask, DMG wrapper, MDM-specific profiles.
- The per-user notifier (still deferred, watchdog spec C5).
- Any change to the watchdog's restart logic.

## Anti-goals

- DA1. A signing key or notary credential that a pull request, fork or untrusted workflow can use.
- DA2. An installer that runs two watchdogs at once, or leaves an old copy running.
- DA3. A page that overclaims: symptoms no source supports (Spotlight or Time Machine stalls), or
  implying Apple reviewed or endorsed the code (notarization is an automated malware scan).
- DA4. Root-run install scripts that trust paths a non-root user can change.
- DA5. An agent or CI job that installs the package (agents never run installers; watchdog
  CLAUDE.md Safety).

## Constraints

- Shipped binary keeps `libc` as its only dependency; `unsafe` rules unchanged.
- Rust production code stays at 100% lines/functions/regions (`.coverage-thresholds.json`).
- Shell scripts: `set -euo pipefail`, absolute tool paths, shellcheck clean, content-tested in
  `tests/` like `tests/scripts.rs` (they are outside llvm-cov, as today).
- Agents and tests never run `installer`, `sudo`, the scripts' root paths, or `launchctl
  bootstrap`/`bootout`; tests may *build* a package and *inspect* it (`pkgutil --expand`,
  `lsbom`, `pkgutil --check-signature`).
- `launchctl print` exit codes: 0 loaded, 113 absent, anything else unknown (fail closed), as in
  the scripts today.

## Approaches

1. **Flat `.pkg` with preinstall/postinstall scripts (chosen).** One Installer window, one
   password; runs immediately; the "Background Items Added" notice names the certificate holder.
   Prior art: macadmins Outset (its SMAppService path commented out "until issues with
   SMAppService are sorted"; postinstall runs `launchctl bootstrap system`), Escrow Buddy, Nudge.
2. **App bundle registering the daemon with `SMAppService.daemon(plistName:)`.** Requires an app
   (the plist must live in the app's `Contents/Library/LaunchDaemons`) and a user approval step;
   Apple DTS: "SMAppService is really intended to be used by apps" and is "not a replacement for
   installer packages and launchctl" (forum threads 771162, 766351). Rejected: more friction, a
   second language, reported registration bugs.
3. **Homebrew / `curl | sudo sh` / notarized zip plus script.** All need Terminal; the last two have
   a weak trust story for a root tool. Rejected for this audience.

The user chose the package route ("signed .pkg on GitHub Releases, CI-built", confirmed 2026-12-11).

## Assumptions

### Confirmed (by the user)

- DC1. Audience: ordinary Mac users without Rust; one download, admin password, installed and
  running; signed with the user's Developer ID and notarized; built by CI; on GitHub Releases. —
  user, 2026-12-11 ("that's right. And I have an apple developer account", "right")
- DC2. A github.io page with clear problem/benefit, source links and a free download. — user:
  "we's need a github.io site wwith clear problem/benefit, links to the source code, and a free
  download/installer"
- DC3. Licence GPL-3.0-or-later. — user: "Let's make it GPL licensed", then "2A"
- DC4. A GitHub issue tracks this work, created from the approved design. — user: "1A"
- DC5. The repository becomes public before the first release, after a content review; the user
  flips the setting. — user: "3 A"
- DC6. Supported: macOS 15 and later, universal binary (Apple silicon and Intel). — user: "4 A"
- DC7. The binary moves to `/Library/PrivilegedHelperTools/fseventsd-watchdog` for **both** the
  package and `scripts/install.sh`; both remove an old `/usr/local/libexec/fseventsd-watchdog`;
  plist, log and lock paths are unchanged; the root-only folder check stays;
  `/Library/PrivilegedHelperTools` is created by root if missing. — user: "5 B", restatement
  confirmed "8A". This supersedes the binary path in watchdog spec C-A6.
- DC8. Keep the launchd label `local.fseventsd-watchdog` (mutually exclusive with Hixie's script,
  which installs a plist with that name). — user: "6 A"
- DC9. Uninstall: a second signed, notarized "Uninstall fseventsd-watchdog" package on each release,
  plus a Terminal command on the page. — user: "7 A"

### Unconfirmed (agent proposals; reviewers may question these)

- DA-1. Package identifier and code-signing identifier `io.github.dsifry.fseventsd-watchdog`
  (uninstall package: `io.github.dsifry.fseventsd-watchdog.uninstall`).
- DA-2. Notarization uses an App Store Connect API key (not an Apple ID app-specific password).
- DA-3. A tag push builds a **draft** release; the user installs it on a real Mac and publishes by
  hand. `releases/latest` ignores drafts, so the page's link only moves on publish.
- DA-4. Signing secrets live in a GitHub environment `release` with the user as required reviewer,
  used only by the tag-triggered release job; third-party actions are pinned to commit SHAs.
- DA-5. The page is static HTML/CSS in `site/`, deployed by a Pages Actions workflow (not from
  `/docs`, which holds internal design docs).
- DA-6. First public version is `0.2.0` (the binary path change is user-visible).
- DA-7. The Background Items notice and System Settings show the name on the user's Developer ID
  certificate (for an individual account, their legal name); the page says so. Not objected to.
- DA-8. A pkg-installed legacy LaunchDaemon runs without an approval step and only shows the
  notice (README "The Background Items Added notice"; vendor pages). Fact to verify on the first
  manual install; if wrong, the page and Installer conclusion text change, not the design.

## Design

### 1. Binary location move (DC7)

- The plist's `ProgramArguments` becomes `/Library/PrivilegedHelperTools/fseventsd-watchdog`.
  (`Config` has no field for the watchdog's own path; label, plist path, log and lock unchanged.)
- The user-facing hint in `src/types.rs:89` ("reinstall with scripts/install.sh") becomes
  route-neutral: "the watchdog must run as root; reinstall it (see the README)". Tests that pin
  the string change with it.
- `scripts/install.sh`: destination and temp names move; the root-only check covers `/`,
  `/Library`, `/Library/PrivilegedHelperTools` (created `root:wheel 0755` after `/` and `/Library`
  pass, then checked) and `/Library/LaunchDaemons`; the `/usr/local` creation logic is removed.
  After a successful bootstrap it removes an old `/usr/local/libexec/fseventsd-watchdog` (and its
  `.new` temp) only if it is a regular file whose parent chain passes the root-only check; if not,
  it says so and leaves it.
- `scripts/install.sh` also installs the uninstall helper
  `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` (§4) with the same temp-name, `mv`
  and folder-check rules, so both routes install the same three files (D-G6) and the page's
  Terminal uninstall works for source users too.
- `scripts/uninstall.sh` removes both the new and the old binary locations and the helper (each planned only if
  its parent chain passes the check), plist and temps; keeps log and lock as today.
- README, plist comment and `tests/scripts.rs` path checks follow.

### 2. Shared root-side logic

One file, `pkg/lib/common.sh`, holds the functions both packages and the source scripts' root
steps need: `query_job` (0/113/other), `job_loaded_or_die`, `wait_until_unloaded` (70 s),
`require_root_only_dir`, `require_root_only_parents`, `require_file_or_absent`. The source scripts
keep their user-side guards (EUID, terminal, cargo) and `sudo` prefixes; they may source the
shared file or keep a copy, **but** a test asserts the function bodies are identical wherever they
appear (as `uninstall_and_install_use_the_same_folder_check` does today). Builder's choice which.

### 3. Install package `fseventsd-watchdog.pkg`

- **Payload** (`pkgbuild --root`, `--ownership recommended`, `--install-location /`):
  `/Library/PrivilegedHelperTools/fseventsd-watchdog` (root:wheel 0755),
  `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` (root:wheel 0755, §4) and
  `/Library/LaunchDaemons/local.fseventsd-watchdog.plist` (root:wheel 0644). The payload's
  directory entries must not change the owner or mode of `/Library`,
  `/Library/PrivilegedHelperTools` or `/Library/LaunchDaemons` (checked by a test on the built
  package's bill of materials).
- **preinstall** (root, no terminal; `$3` is the target volume):
  1. If `$3` is not `/`, exit 0 (files land on another volume; nothing is started or stopped).
  2. Root-only check of `/`, `/Library`, `/Library/PrivilegedHelperTools` (if present),
     `/Library/LaunchDaemons`; destinations must be regular files or absent. Any failure: print
     the reason (goes to `/var/log/install.log`) and exit 1, so Installer reports failure and
     nothing is written.
  3. If the job is loaded, `launchctl bootout system <plist>` then by label if still loaded; wait
     until absent; unknown status or timeout: exit 1.
- **postinstall** (`$3` = `/` only):
  1. Count existing log lines; `launchctl bootstrap system <plist>`. Failure: print the Login Items
     hint (same text as `install.sh:341`) and exit 1 (Installer shows failure; files stay).
  2. Wait up to 10 s for a new `start` line; run `<binary> --check`. A non-zero result or no start
     line is logged as a warning only; exit 0 (same policy as the source installer).
  3. Remove an old `/usr/local/libexec/fseventsd-watchdog` per §1's rule.
- **Distribution** (`productbuild --distribution`): title, `allowed-os-versions` min 15.0,
  `hostArchitectures` arm64,x86_64, a Welcome pane (what gets installed, that it runs as root,
  the Background Items notice naming the developer), the GPL licence pane, a Conclusion pane (how
  to check: `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check`; how to uninstall).
- Installing the same or a newer version over an existing install upgrades in place (preinstall
  stops, payload replaces, postinstall starts). Downgrades are allowed (no version gate).

### 4. Uninstall

- `pkg/uninstall.sh` (root mode, no terminal, no `sudo` inside): plan removal of the binary (new
  and old locations), plist, temps and itself, each only if its parent chain passes the root-only
  check; boot out the job if loaded (by plist path only if the plist was planned, else by label —
  folds in `oxk.82`); wait until absent (fail closed); remove planned files; `pkgutil --forget`
  both package ids (ignore "no receipt"); keep log and lock; print what it did.
- Terminal route (DC9): `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`.
- `Uninstall-fseventsd-watchdog.pkg`: payload-free (`pkgbuild --nopayload --scripts`), its
  postinstall runs the same `pkg/uninstall.sh` content (copied into the scripts dir at build
  time, so it works even if the installed copy is missing). Signed and notarized like the
  installer.
- `scripts/uninstall.sh` (source users) keeps its user-side guards and calls the same logic.

### 5. Build script `scripts/build-pkg.sh`

Runnable locally without any secrets, so tests can exercise it:

- Input: a version and a path to a universal binary; optional signing identity names.
- Output dir: `dist/` containing `fseventsd-watchdog.pkg`, `Uninstall-fseventsd-watchdog.pkg`.
- Without identities it builds unsigned packages (for tests); with them it passes
  `--sign <installer identity> --timestamp` to `productbuild` and **fails on**
  "unable to build chain to self-signed root" (forum 817887: a notarized pkg was rejected on
  macOS 26.3 after that warning; DTS suggested an incomplete chain).
- Never signs the binary itself (the workflow does, so the identity stays in CI) and never installs.

### 6. Release workflow `.github/workflows/release.yml`

- Trigger: push of a tag `v*.*.*`; `environment: release` (DA-4); `permissions: contents: write`
  only; runs on `macos-latest`. No `pull_request` trigger; secrets never reach PR workflows.
- Steps:
  1. Checkout; assert the tag equals `v` + `Cargo.toml` version and the tagged commit is on `main`.
  2. `cargo test` (fast fail), then build `aarch64-apple-darwin` and `x86_64-apple-darwin` with
     `--release --locked` and `MACOSX_DEPLOYMENT_TARGET=15.0`; `lipo -create`; assert
     `lipo -archs` = `x86_64 arm64`.
  3. Import the Developer ID Application and Installer identities into a temporary keychain
     (created, unlocked, partition list set, deleted in an `always()` step).
  4. `codesign -s "Developer ID Application: …" -f --timestamp -o runtime
     -i io.github.dsifry.fseventsd-watchdog <binary>`; no entitlements;
     `codesign --verify --strict` and assert the runtime flag.
  5. `scripts/build-pkg.sh` with the installer identity.
  6. `xcrun notarytool submit … --key … --key-id … --issuer … --wait` for each package; on any
     result but Accepted, print `notarytool log` and fail. `xcrun stapler staple` each.
  7. Verify: `pkgutil --check-signature`, `xcrun stapler validate`, `spctl -a -vv -t install`
     (must say accepted / Notarized Developer ID).
  8. `shasum -a 256` → `SHA256SUMS`; create a **draft** release `v<version>` with the two packages
     and `SHA256SUMS` under fixed names, release notes from the tag message.
- Secrets (names fixed so docs and workflow agree): `DEVELOPER_ID_APP_P12_BASE64`,
  `DEVELOPER_ID_APP_P12_PASSWORD`, `DEVELOPER_ID_INSTALLER_P12_BASE64`,
  `DEVELOPER_ID_INSTALLER_P12_PASSWORD`, `NOTARY_KEY_P8_BASE64`, `NOTARY_KEY_ID`,
  `NOTARY_ISSUER_ID`. Non-secret variables: `DEVELOPER_ID_APP_NAME`,
  `DEVELOPER_ID_INSTALLER_NAME` (the full identity names).
- `docs/RELEASING.md`: step-by-step for the user — create both certificates, export .p12s, create
  the API key, add secrets and the `release` environment, the first manual notarization if the team
  is new to notarization, cutting a release, testing the draft, publishing.

### 7. CI additions (`.github/workflows/ci.yml`)

- Run the existing test suite (including OS contract tests) on `macos-15` and `macos-15-intel`
  besides `macos-latest`; coverage gate stays on `macos-latest` only.
- A job that builds an unsigned universal binary and runs `scripts/build-pkg.sh` unsigned, then
  the package-inspection tests (§9). Never installs.

### 8. Project page (`site/`, GitHub Pages)

- One `site/index.html` with a small stylesheet; no JavaScript, trackers or external fonts.
  Deployed by `.github/workflows/pages.yml` (`actions/upload-pages-artifact` +
  `actions/deploy-pages`) on push to `main` touching `site/**`, and by hand.
- Content, top to bottom:
  1. One sentence on the problem, one on the fix; **Download** button →
     `https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/fseventsd-watchdog.pkg`;
     under it "macOS 15 or later · Apple silicon and Intel · free and open source (GPL-3.0)",
     links to the source and to all releases (fallback if the link breaks).
  2. "Is this you?" — how to see fseventsd's memory in Activity Monitor; the supported symptoms only
     (memory and swap filling, high CPU, a stalled Mac; DA3). If fseventsd is a few MB, you don't
     need this.
  3. What it does and never does (from README "What it does"): restarts only the system fseventsd,
     only on the warning or over 1 GiB twice, at most once per 15 minutes; no network, no settings.
  4. "It runs as root — why you can trust it": open source; signed with Developer ID and notarized
     (and what notarization is and is not); built by public CI from the tagged source (link to the
     release workflow's runs list); `SHA256SUMS` attached to each release; what gets installed.
     The page text is the same for every release (no version, hash or run id on it), so releasing
     never needs a page change.
  5. What you'll see: Installer, password, the "Background Items Added" notice naming the
     developer, and how turning it off stops the watchdog.
  6. Check it's working (`--check` command), uninstall (package link + Terminal command), what a
     restart costs (Time Machine deep scan, from the watchdog README), when to uninstall (Apple
     ships a fix).
  7. Footer: not affiliated with Apple; links to forum thread 849819 and the write-ups.
- States: before the first release is published the download link 404s, so the Pages workflow is
  enabled (human checkpoint H4) only after the first release is published.
- Accessibility: semantic headings, visible focus, sufficient contrast, link text that says where
  it goes, works without CSS.

### 9. Repository changes

- `LICENSE` (GPL-3.0 text), `license = "GPL-3.0-or-later"` and `repository` in `Cargo.toml`, a
  licence line in the README and page.
- README: a new top "Install" section for the download (package) route; the source route moves to
  "Build from source"; "It is not signed" becomes "Signed and notarized releases" for the package
  route while keeping the build-yourself trust note for source users; uninstall for both routes.
- Content review before going public (H2): list what becomes public (`docs/`, `.beads/`, history,
  any personal data or secrets) for the user to decide on; nothing is deleted without the user's
  answer.

### Security summary

- Trust boundaries: (a) GitHub Actions secrets → only the `release` environment, tag-triggered,
  reviewer-gated, SHA-pinned actions; (b) package scripts run as root on the user's Mac → they
  check folder ownership before writing or removing (DA4), use absolute paths, take no input from
  the environment or the user, and fail closed on launchd ambiguity; (c) the page is static with no
  third-party content.
- A leaked Developer ID key lets someone sign malware in the user's name: keys only in encrypted
  secrets, temporary keychain deleted after the job, `docs/RELEASING.md` says how to revoke.
- Notarization is described on the page as an automated scan, never as a review.

## Testing

- Rust: unit tests for the changed path constant and hint text; existing 100% gate.
- Scripts (`tests/pkg_scripts.rs`, same style as `tests/scripts.rs`): syntax, shellcheck, strict
  mode, absolute tools; constants match `PRODUCTION`; preinstall refuses each kind of bad folder
  and odd destination before any launchctl call (function harness with fake `stat`/`launchctl`,
  never real commands); `$3 != /` skips launchctl; three-way launchd status and fail-closed waits;
  postinstall treats `--check` failure as a warning and bootstrap failure as an error; uninstall
  plans only checked paths, boots out by path only when the plist was planned, forgets both
  receipts, keeps log and lock; old-location cleanup rule; shared functions identical everywhere.
- Package build (`tests/pkg_build.rs`, macOS only, no install): run `scripts/build-pkg.sh` unsigned
  on a test binary; expand with `pkgutil --expand`; assert payload paths, owners and modes from
  `lsbom`, no directory entry that would change `/Library*` modes, scripts present and executable,
  Distribution min OS 15.0 and both architectures, uninstall package has no payload.
- Release workflow: a test parses `release.yml` and asserts: tag-only trigger, `environment:
  release`, every `uses:` pinned to a 40-hex SHA, no `pull_request`, keychain cleanup step has
  `if: always()`, the draft flag, the verification commands present.
- Page: a test checks the download URL, the source link, required sections, and that no external
  script/font/tracker URL appears.
- Manual (the user, H3): fresh install, upgrade over the source install (old `/usr/local/libexec`
  copy removed), reinstall same version, uninstall package, Terminal uninstall, `--check` OK;
  on Apple silicon macOS 26 at least; Intel and macOS 15 when available.

## Definition of Done

1. Binary path moved (DC7) everywhere; old location cleaned; all existing tests updated; 100% gate.
2. `pkg/` scripts, `scripts/build-pkg.sh` and their tests; unsigned packages build in CI.
3. `release.yml`, `pages.yml`, CI matrix, `docs/RELEASING.md`.
4. `site/index.html` with the content in §8 and its test.
5. LICENSE, Cargo metadata, README rewrite.
6. Content-review list delivered to the user before the repo goes public.
7. `cargo fmt --check`, clippy `-D warnings`, `cargo test`, coverage gate, shellcheck pass; CI green
   on all runners.
8. Acceptance (user): a tagged draft release whose packages pass `spctl` as Notarized Developer ID;
   the user installs it on their Mac, `--check` prints OK, then publishes; the page is live and its
   Download button fetches that package.

## Human checkpoints

- H1. Before the release workflow is first run: the user creates certificates, API key, secrets and
  the `release` environment (`docs/RELEASING.md`).
- H2. Content review list → the user decides → the user makes the repo public.
- H3. First draft release → the user installs and tests it → publishes.
- H4. The user enables Pages with "GitHub Actions" as the source (after H3).

## Builder's calls (settled during the builder check)

- Source installs also install the uninstall helper; all three uninstall routes remove it
  (keeps D-G6: same files either way).
- The page names no release version, hash or workflow run; it links to Releases and the release
  workflow's runs, so a release never needs a `site/` commit.

## Left to the builder

Exact file split between `pkg/` and `scripts/`, how the source scripts share the common functions
(source vs. identical copy with a parity test), Installer pane wording within §3, page wording and
styling within §8, and the work-unit split.

## Follow-ups (not in this project)

- A minimal companion app with `AssociatedBundleIdentifiers` so System Settings shows the product
  name instead of the developer's name (DTS-suggested; mixed reports).
- Build provenance attestations (`actions/attest`).
- Homebrew cask.
- Per-user notifier (watchdog spec C5).
- `oxk.76` (installer finds cargo in Homebrew rustup) stays relevant for source installs.
