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
- DC10. The pre-release signing check is a trial run started by a throwaway trial tag
  `v<Cargo version>-dryrun.N` (for example `v0.2.0-dryrun.1`); there is no `workflow_dispatch`.
  A trial tag passes the same version check, approval and CI-passed check as a real tag, signs,
  notarizes and verifies, creates **no** GitHub release, and keeps the signed packages as workflow
  artifacts for 7 days; any other tag shape stops before the signing keys are touched; the user
  deletes the trial tag afterwards. — user: "10B", then "A yes that is right" to this restatement

- DC11. During uninstall, an old `/usr/local/libexec` copy whose folder fails the root-only check is
  skipped with a message and the uninstall finishes; it is never part of the all-or-nothing
  removal plan. — user: "13A" (Decision 13, 2026-12-12)

### Unconfirmed (agent proposals; reviewers may question these)

- DA-1. Package identifier and code-signing identifier `io.github.dsifry.fseventsd-watchdog`
  (uninstall package: `io.github.dsifry.fseventsd-watchdog.uninstall`).
- DA-2. Notarization uses an App Store Connect API key (not an Apple ID app-specific password).
- DA-3. A tag push builds a **draft** release; the user installs it on a real Mac and publishes by
  hand. `releases/latest` ignores drafts, so the page's link only moves on publish.
- DA-4. Signing secrets live in a GitHub environment `release` with the user as required reviewer,
  deployment limited to tags `v*.*.*` (which also matches trial tags, DC10), used only by the
  tag-triggered `sign` job; third-party actions are pinned to commit SHAs.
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
  route-neutral and leads with the common fix: "the watchdog must run as root: run it with sudo, or
  reinstall it from https://dsifry.github.io/fseventsd-watchdog/". The three test copies of the string
  change with it.
- `scripts/install.sh`: destination and temp names move; the root-only check covers `/`,
  `/Library`, `/Library/PrivilegedHelperTools` and `/Library/LaunchDaemons`. A missing
  `/Library/PrivilegedHelperTools` is created `root:wheel 1755` (macOS's own mode for it) after `/`
  and `/Library` pass, then checked; the `/usr/local` creation logic is removed. After a successful
  bootstrap it removes an old `/usr/local/libexec/fseventsd-watchdog` (and its `.new` temp) only if
  it is not a symlink, is a regular file, and its parent chain passes the root-only check; otherwise
  it says so and leaves it.
- `scripts/install.sh` also installs the uninstall helper
  `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` (§4) with the same temp-name, `mv`
  and folder-check rules, so both routes install the same three files (D-G6).
- `scripts/uninstall.sh` removes the new-location binary, the helper, plist and temps (each
  planned only if its parent chain passes the check, otherwise the uninstall refuses), and the old
  location only through the §1 old-location rule (removed if safe, otherwise left with a message;
  DC11); keeps log and lock as today; and, like
  the helper, runs `pkgutil --forget io.github.dsifry.fseventsd-watchdog` (ignoring "no receipt"),
  so a package install removed from source leaves no stale receipt.
- README, plist comment and `tests/scripts.rs` path checks follow.

### 2. Shared root-side logic and self-contained installed scripts

- `pkg/lib/common.sh` is the single source of the root-side logic: the helpers `query_job`
  (0/113/other), `job_loaded_or_die`, `wait_until_unloaded` (70 s), `require_root_only_dir`,
  `require_root_only_parents`, `require_file_or_absent`, `require_plain_file`, and the sequences `stop_job` (bootout by
  plist path if the plist is planned/checked, else by label; then wait; fail closed — folds in
  `oxk.82`), `start_job_and_wait_for_start_line`, `remove_old_location`, `plan_removal`,
  `planned`. Commands that need root go through a prefix variable `AS_ROOT` (`/usr/bin/sudo` in the
  source scripts, empty in root-run scripts), so one body serves both. It is expanded as
  `${AS_ROOT:+"$AS_ROOT"}` so an empty value adds no empty argument.
- `common.sh` holds no `die`, `step` or refusal-message text: each script defines its own `die`
  and `step` (and its own refusal wording) before the inlined `common.sh`, because the source
  scripts talk to a Terminal user and the package scripts write to the Installer log.
- Moving the existing functions out of `scripts/install.sh` and `scripts/uninstall.sh` into
  `common.sh` keeps today's tests meaningful: `tests/scripts.rs`'s `function_body` extraction is
  re-pointed at `common.sh` for the moved functions, and a new test asserts each source script
  sources `common.sh` and no longer defines the moved functions itself. Each existing assertion
  is kept (moved, not dropped); the PR lists any whose wording changed.
- **Every file that runs as root on a user's Mac is self-contained** — the package's preinstall
  and postinstall, the uninstall package's script, and the installed helper. `build-pkg.sh`
  produces them by inlining `common.sh` at build time; `scripts/install.sh` installs a helper built
  the same way (a small `scripts/assemble.sh` used by both, or equivalent). None of them sources or
  `.`-includes anything at run time. The source scripts run from the checkout and may source
  `common.sh` directly.
- **Root-run script prologue:** `#!/bin/bash -p` (ignores `BASH_ENV`/`ENV` and imported functions),
  then `set -euo pipefail`, `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, `IFS` reset, `umask 022`,
  `unset CDPATH`. Package scripts use only `$3` (target volume), never `$1`/`$2`.
- Every message a package script prints starts with `fseventsd-watchdog:` and is one sentence that
  says what happened and what to do next.
- Root-run scripts refer to installed files only by their constant paths
  (`/Library/PrivilegedHelperTools/fseventsd-watchdog`, …), never by a path built from `$3`, the
  script's own location or the environment.

### 3. Install package `fseventsd-watchdog.pkg`

- **Payload** (`pkgbuild --root`, `--ownership recommended`, `--install-location /`), staged with
  exact modes so Installer never changes existing folders: `/Library` 0755, `/Library/LaunchDaemons`
  0755, `/Library/PrivilegedHelperTools` 1755 (all root:wheel), and the staging root `.` itself
  pinned at root:wheel 0755 (it maps to `/`); files
  `/Library/PrivilegedHelperTools/fseventsd-watchdog` (root:wheel 0755),
  `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` (root:wheel 0755, §4) and
  `/Library/LaunchDaemons/local.fseventsd-watchdog.plist` (root:wheel 0644).
- **Boot volume only:** the Distribution has
  `<domains enable_localSystem="true" enable_anywhere="false" enable_currentUserHome="false"/>`,
  so Installer offers no other destination.
- **preinstall** (root, no terminal):
  1. If `$3` is not `/`, exit 1: "fseventsd-watchdog: this package installs only on the startup
     disk; open it again and install on the startup disk." (Defence in depth for
     `installer -target`.)
  2. Root-only check of `/`, `/Library`, `/Library/PrivilegedHelperTools` (if present),
     `/Library/LaunchDaemons`; destinations must be regular files or absent, never symlinks. Any
     failure: one prefixed sentence naming the folder, the problem and the next step (for
     example "…is writable by users other than root, so it is not safe to install there; see
     https://dsifry.github.io/fseventsd-watchdog/#install-failed"), exit 1; nothing is written.
  3. `stop_job` (§2); unknown launchd status or timeout: exit 1 with "fseventsd-watchdog: could
     not tell whether the running watchdog stopped; restart the Mac and open the installer
     again."
- **postinstall:**
  1. `start_job_and_wait_for_start_line`. Bootstrap failure: print "fseventsd-watchdog: macOS did
     not start the watchdog. If you turned it off in System Settings > General > Login Items &
     Extensions, turn it on and open this installer again." and exit 1 (Installer shows failure;
     files stay; nothing is running — same as a source install that failed at that step).
  2. Run `/usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin
     /Library/PrivilegedHelperTools/fseventsd-watchdog --check` (clean environment, constant
     path); a non-zero result or no start line within 10 s is logged as a prefixed
     warning only; exit 0. This differs on purpose from `scripts/install.sh`, which exits 1: the
     watchdog is already running, and Installer has no warning state, so a failure would wrongly
     say nothing was installed. The Conclusion pane tells the user how to run the check.
  3. `remove_old_location` (§1 rule).
- **Distribution** (`productbuild --distribution`): title "fseventsd-watchdog <version>" (the
  version also goes to `pkgbuild --version`, so the receipt records it),
  `allowed-os-versions` min 15.0, `hostArchitectures` arm64,x86_64, the `domains` element above,
  and three panes:
  - *Welcome:* what gets installed (three files), that it runs as root, the "Background Items
    Added" notice naming the developer, that it upgrades an existing install, and **"If Installer
    says the installation failed"**: turn the item on in Login Items & Extensions, then open the
    installer again; for the reason, choose Window > Installer Log, pick "Show All Logs" in its
    menu, and search for `fseventsd-watchdog:`. Help and details:
    https://dsifry.github.io/fseventsd-watchdog/.
  - *Read Me* (not a licence pane, so no Agree sheet): "Free software under the GNU GPL v3 or
    later" with the source link and the page URL.
  - *Conclusion:* how to check it works without Terminal (Activity Monitor, All Processes, shows
    `fseventsd-watchdog`), and with Terminal (how to open it, that the password is not shown while
    typing, the command, and what an `OK` result looks like); what to do if it does not say OK;
    how to uninstall; the page URL.
- Installing the same or a newer version over an existing install upgrades in place. A failure
  after preinstall's stop leaves the watchdog stopped (fail closed); the Welcome text and page say
  to fix the cause and run the installer again. Downgrades are allowed (no version gate; see
  `docs/RELEASING.md` for withdrawing a bad release).

### 4. Uninstall

- `pkg/uninstall-helper.sh` (named so it is not confused with the source route's
  `scripts/uninstall.sh`), assembled self-contained (§2), root-run prologue. It is installed as
  `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` and is also the uninstall
  package's script. Contract:
  - Mode is chosen only by an explicit argument: with no arguments it is the Terminal helper.
    The uninstall package's `postinstall` **is** the assembled helper body itself, whose last line
    is `main --package "$3"`; the installed helper is the same body ending in `main "$@"`. Neither
    calls the installed helper or any sibling file, so the uninstall package works on Macs that
    never had the helper (older source installs). Any other argument: exit 2 with "fseventsd-watchdog: unknown option
    <arg>; run it with no options." It never guesses the mode from `$0` or the environment.
  - Refuses unless EUID is 0: "fseventsd-watchdog: run this with sudo, for example
    `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`."
  - In `--package` mode, acts only if the volume is `/` (else exit 1, as §3).
  - `plan_removal` of the binary, plist, temps and the helper itself (new location only; the old
    location goes through the §1 old-location rule, DC11);
    `stop_job`; remove planned files, **the helper last** (unlink is safe while bash reads the open
    file; a comment says so); `pkgutil --forget io.github.dsifry.fseventsd-watchdog` (ignore "no
    receipt"); keep log and lock; print what was removed and what was kept and why.
  - The uninstall package's own receipt may be written after its script runs, so it can remain;
    harmless and documented.
- Terminal route (DC9): `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`. Source
  installs made before this change do not have the helper; the page and README tell them to use the
  uninstall package or `scripts/uninstall.sh` from their checkout.
- `Uninstall-fseventsd-watchdog.pkg`: `pkgbuild --nopayload --scripts` wrapped by `productbuild`
  with its own Distribution (title "Uninstall fseventsd-watchdog", boot-volume-only `domains`, min
  OS 15.0), a Welcome pane ("this removes fseventsd-watchdog; Installer calls this an
  installation"; **if Installer says it failed**: choose Window > Installer Log, pick "Show All
  Logs", search for `fseventsd-watchdog:`, follow that line's next step, then open the uninstaller
  again; the page URL) and a Conclusion pane (what was removed, that the log and lock folder are kept and
  why, that the Login Items entry may linger until macOS tidies it). Signed and notarized like the
  installer.
- `scripts/uninstall.sh` (source users) keeps its user-side guards and uses the same `common.sh`
  sequences.
- `scripts/install.sh` checks the assembled helper with `require_plain_file` (a regular file, not a
  symlink) before copying it, as it does for the binary.

### 5. Build script `scripts/build-pkg.sh`

- Arguments: version, path to a universal binary, output directory (default `dist/`), optional
  installer identity name. Never signs the binary, never installs.
- Assembles the self-contained scripts (§2), stages the payload with exact modes (§3), runs
  `pkgbuild` then `productbuild --distribution` for **both** packages; with an identity it adds
  `--sign <identity> --timestamp` and **fails on** "unable to build chain to self-signed root"
  (forum 817887: a notarized pkg was rejected on macOS 26.3 after that warning; DTS suggested an
  incomplete chain).
- Output: `fseventsd-watchdog.pkg`, `Uninstall-fseventsd-watchdog.pkg`.

### 6. Release workflow `.github/workflows/release.yml`

- Trigger: push of a tag `v*.*.*` only (no `workflow_dispatch`, no `pull_request`). Top-level
  `permissions: {}`; per-job grants only.
- Tag kinds (DC10), decided by the first step of `build` before anything else runs: a **release
  tag** matches `^v[0-9]+\.[0-9]+\.[0-9]+$`; a **trial tag** matches
  `^v[0-9]+\.[0-9]+\.[0-9]+-dryrun\.[0-9]+$`; anything else fails the run with
  "fseventsd-watchdog: tag <tag> is neither a release tag (v1.2.3) nor a trial tag
  (v1.2.3-dryrun.1); see docs/RELEASING.md", so `sign` (and the keys) never starts. `build`
  outputs `kind=release|trial` and the version part; `sign` reads only that output, never the raw
  ref.
- **Job `build`** (no environment, no secrets, no caches, `permissions: contents: read, actions:
  read` — the second for the CI-passed check), on a pinned image (`macos-26`; prints `sw_vers` and
  `xcodebuild -version`):
  1. Checkout with `fetch-depth: 0` and `persist-credentials: false`. For both kinds: assert the tag's
     version part = `Cargo.toml` version, the commit is on `main`, and a run of `ci.yml` with event `push`, branch
     `main` and `head_sha` equal to the tagged commit concluded `success` (GitHub API; a missing or
     still-running CI run fails the release, so tag only after CI on `main` is green), and the
     tag is annotated (`git cat-file -t "$TAG"` is `tag`, after re-fetching the tag itself as in
     `sign` step 6), so release notes are never empty. Context
     values reach scripts only through `env:`, never `${{ }}` inside `run:`.
  2. Toolchain from `rust-toolchain.toml` (a pinned version that lists both targets and the
     components); first build `aarch64-apple-darwin` and `x86_64-apple-darwin` with
     `--release --locked` and `MACOSX_DEPLOYMENT_TARGET=15.0`, `lipo -create` into a directory
     outside `target/`, and assert the set of `lipo -archs` is {arm64, x86_64}; only then
     `cargo test --locked` (so nothing the tests run can touch the shipped binary). Upload the
     unsigned universal binary as an artifact.
- **Job `sign`** (`needs: build`, `environment: release`, `permissions: contents: read`, no caches,
  no third-party actions except pinned checkout (`persist-credentials: false`) and artifact
  download):
  1. Decode the .p12s and .p8 into `$RUNNER_TEMP` (mode 600); create a temporary keychain with a
     random per-run password; import both identities; set the partition list. Secrets appear only
     in the `env:` of the steps that use them; no `set -x`.
  2. `codesign -s "$DEVELOPER_ID_APP_NAME" -f --timestamp -o runtime
     -i io.github.dsifry.fseventsd-watchdog <binary>`; no entitlements; `codesign --verify
     --strict`; assert the runtime flag.
  3. `scripts/build-pkg.sh` with the installer identity.
  4. `xcrun notarytool submit … --key … --key-id … --issuer … --wait` for each package; on anything
     but Accepted print `notarytool log` and fail; `xcrun stapler staple` each.
  5. Verify: `pkgutil --check-signature` (Team ID matches the `DEVELOPER_TEAM_ID` variable),
     `xcrun stapler validate`, `spctl -a -vv -t install` (accepted, Notarized Developer ID); print
     the SHA-256 of each package to the job log, so the log and `SHA256SUMS` can be compared.
  6. Trial tag: upload both signed packages as a workflow artifact
     `fseventsd-watchdog-<tag>-signed` with `retention-days: 7`, print "Trial run passed: signed
     and notarized; no release created; delete the tag (see docs/RELEASING.md)", and stop.
     Release tag: `shasum -a 256` → `SHA256SUMS`; upload the two packages and `SHA256SUMS` as an
     artifact for `publish`.
  7. `if: always()`: delete the keychain, the decoded key files, and restore the keychain search
     list.
- Secrets: `DEVELOPER_ID_APP_P12_BASE64`, `DEVELOPER_ID_APP_P12_PASSWORD`,
  `DEVELOPER_ID_INSTALLER_P12_BASE64`, `DEVELOPER_ID_INSTALLER_P12_PASSWORD`,
  `NOTARY_KEY_P8_BASE64`, `NOTARY_KEY_ID`, `NOTARY_ISSUER_ID` — all stored as **environment**
  secrets of `release`, none as repository secrets, so no other job can read them. Variables:
  `DEVELOPER_ID_APP_NAME` and `DEVELOPER_ID_INSTALLER_NAME` (the full certificate names as
  Keychain Access shows them, for example `Developer ID Application: Jane Doe (AB12CD34EF)` and
  `Developer ID Installer: Jane Doe (AB12CD34EF)`), `DEVELOPER_TEAM_ID` (the ten characters in the
  brackets).
- **Job `publish`** (`needs: sign`, release tags only, `permissions: contents: write`, no
  environment, no secrets): download the signed artifact; release notes from
  `git tag -l --format='%(contents)'` into a file, after re-fetching the tag itself
  (`git fetch --force origin "refs/tags/$TAG:refs/tags/$TAG"`, because checkout can leave a
  lightweight copy without the annotation); create a **draft** release with the two packages and
  `SHA256SUMS` under fixed names (`--notes-file`). So the job holding the keys never has write
  access to the repository.
- `docs/RELEASING.md`, step by step for the user:
  - create both Developer ID certificates and export the .p12s; create a **Developer-role** team
    API key; add secrets and variables;
  - create the `release` environment with the user as required reviewer and deployment limited to
    tags `v*.*.*`; before approving a run, check that the commit SHA it shows is the one you
    tagged; turn on immutable releases for the repository so a published release's files cannot be
    swapped; add a tag ruleset so only admins create, update (move) or delete `v*` tags; protect `main`
    (pull requests required, no force-push, no deletion); require approval before workflows run for
    pull requests from forks or first-time contributors;
  - a trial run before the first release (new teams can get "Team is not yet configured for
    notarization"): with `Cargo.toml` already at the new version on `main` and CI green, push an
    annotated trial tag `v<version>-dryrun.1`, approve the run, download the artifact and try the
    package; then delete the tag (`git push --delete origin v<version>-dryrun.1` and
    `git tag -d v<version>-dryrun.1`); a later trial uses `-dryrun.2`;
  - cutting a release: bump `Cargo.toml` on `main` via PR, then an **annotated** tag (its message
    is the release notes);
  - testing the draft (the H3 checklist), publishing; redoing a bad draft (delete draft and tag, or
    bump the patch version);
  - withdrawing a bad published release (delete it or mark it, so `latest` falls back; note older
    signed packages stay installable);
  - certificate and API-key expiry, rotation and revocation.

### 7. CI additions (`.github/workflows/ci.yml`)

- Run the test suite (including OS contract tests) on `macos-15` and `macos-15-intel` besides
  `macos-latest`; the coverage gate stays on `macos-latest`. If an OS contract test fails on one
  image only, it is not silently skipped: file a bead and mark that test skipped for that image with
  the bead id in the skip message.
- Install shellcheck in CI and set an environment variable that turns the test's "shellcheck
  missing" skip into a failure. Shellcheck runs on the assembled root-run files too, not only on
  their sources.
- `ci.yml` takes its toolchain from `rust-toolchain.toml` (same version, components and targets as
  the release), instead of its own toolchain line.
- A job that builds an unsigned universal binary and runs `scripts/build-pkg.sh` unsigned into a
  temp directory, then the package-inspection tests (§Testing). Never installs.
- All workflows pin third-party actions to commit SHAs and declare `permissions:` explicitly.

### 8. Project page (`site/`, GitHub Pages)

- One `site/index.html` with a small stylesheet; no JavaScript, trackers or external fonts.
  `.github/workflows/pages.yml` (`actions/upload-pages-artifact` + `actions/deploy-pages`, SHA
  pinned) is `workflow_dispatch`-only until H4; after H4 it also runs on pushes to `main` touching
  `site/**`, gated on the repository variable `PAGES_ENABLED == 'true'`, so it never fails before
  Pages exists.
- The page names no version, hash or workflow run, so releases never need a page change.
- Each part below is its own `<h2>` with a stable `id` (`problem`, `is-this-you`, `what-it-does`,
  `trust`, `what-youll-see`, `check`, `install-failed`, `updating`, `uninstall`), so the Installer
  panes, script messages and README can link straight to a part.
- Content, top to bottom:
  1. One sentence on the problem, one on the fix; a button **"Download installer (.pkg, macOS 15 or
     later)"** →
     `https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/fseventsd-watchdog.pkg`;
     under it "Apple silicon and Intel · free and open source (GPL-3.0)", links to the source and
     to all releases (fallback if the link breaks), and a line "Not sure you need it? See
     [Is this you?](#is-this-you)".
  2. "Is this you?" — how to see fseventsd's memory in Activity Monitor; the supported symptoms only
     (memory and swap filling, high CPU, a stalled Mac; DA3). If fseventsd is a few MB, you don't
     need this.
  3. What it does and never does (from README "What it does"): restarts only the system fseventsd,
     only on the warning or over 1 GiB twice, at most once per 15 minutes; no network, no settings.
     If Hixie's fseventsd watchdog is installed, installing replaces only its launchd plist (same
     launchd name), so his script stops running; his other files are left alone.
  4. "It runs as root — why you can trust it": open source; signed with Developer ID (Team ID
     shown) and notarized, with what notarization is and is not; how to verify a download
     (`pkgutil --check-signature ~/Downloads/fseventsd-watchdog.pkg` shows that Team ID); "built
     and signed by GitHub Actions from the public source; each release run's log lists the SHA-256
     of the packages it made" (link to the release workflow's runs; logs expire after GitHub's
     retention period); `SHA256SUMS` on each release checks the download arrived intact; what gets
     installed.
  5. What you'll see: Installer, password, the "Background Items Added" notice naming the
     developer (it may appear again after an upgrade); turning the item off stops the watchdog,
     and it must be turned back on before reinstalling.
  6. Check it's working: Activity Monitor (no Terminal), or the Terminal command with how to open
     Terminal, the hidden password, and an `OK` example. **If the install fails:** the Welcome-pane
     steps (Login Items, Installer Log, "Show All Logs", search `fseventsd-watchdog:`).
     **Updating:** which version you have (`/Library/PrivilegedHelperTools/fseventsd-watchdog
     --version`, compared with the Releases page); download and open the latest installer; it
     upgrades in place and also replaces a source install; to hear about new versions, watch the
     repository's releases on GitHub or subscribe to the releases Atom feed
     (`https://github.com/dsifry/fseventsd-watchdog/releases.atom`). **Uninstall:** a direct link
     `https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/Uninstall-fseventsd-watchdog.pkg`
     or the Terminal command, what is kept and why; older source installs use the uninstall package
     or `scripts/uninstall.sh`.
     What a restart costs (Time Machine deep scan); when to uninstall (Apple ships a fix).
  7. Footer: not affiliated with Apple; links to forum thread 849819 and the write-ups.
- Accessibility: semantic headings, visible focus, sufficient contrast, link and button text that
  says where it goes, works without CSS.

#### User flows (UI-FLOWS)

| Flow | Trigger | Steps | Visible outcome | Failure state and next step |
|---|---|---|---|---|
| Install | "Download installer" on the page | open pkg → Welcome, Read Me → password → Install | Conclusion pane; "Background Items Added" notice; `fseventsd-watchdog` in Activity Monitor | Installer "failed": Welcome/page `#install-failed` steps (Login Items, Installer Log, Show All Logs, search the prefix) |
| Upgrade | newer installer opened over an install | same as Install | same; old `/usr/local/libexec` copy gone; one Login Items entry | as Install; watchdog left stopped until reinstalled (fail closed) |
| Check | Conclusion or page `#check` | Activity Monitor, or Terminal `--check` | process listed, or `OK` | not `OK`: page `#check` says what to do |
| Uninstall (package) | page link or Releases | open uninstall pkg → password | Conclusion: what was removed and kept | "failed": its Welcome steps, then open it again |
| Uninstall (Terminal) | page `#uninstall` | `sudo …/fseventsd-watchdog-uninstall` | list of removed and kept files | one prefixed sentence with the next step |
| Page, no release yet | visit before H3 publish | Download button | — (GitHub 404) | link to all releases; README says the first release is coming |

### 9. Repository changes

- `LICENSE` (GPL-3.0 text), `license = "GPL-3.0-or-later"` and `repository` in `Cargo.toml`, a
  licence line in the README and page; `rust-toolchain.toml` pinning the toolchain version and
  listing the components (`rustfmt`, `clippy`, `llvm-tools-preview`) and both targets
  (`aarch64-apple-darwin`, `x86_64-apple-darwin`).
- `.gitignore` gains `dist/` (build-pkg's default output).
- README: a top "Install" section for the download route (until the first release is published
  it says "first signed release coming soon" and points to the source route); "Build from source" for the source route;
  "Signed and notarized releases" for the package route while keeping the build-yourself trust note
  for source users; checking, troubleshooting a failed install, updating and uninstalling for both
  routes (same content as page §8.6).
- Content review before going public (H2): list what becomes public — `docs/`, `.beads/`, all
  branches and tags, `refs/pull/*` (cannot be deleted by the owner), whether the beads Dolt sync
  would push `refs/dolt/data` to the public remote, Actions run logs and artifacts, issues and pull
  requests with their comments, and the author emails in commit history — plus a secret scan
  (gitleaks) over all refs and history with its result. Nothing is deleted or rewritten without the user's answer.

### Security summary

- Trust boundaries: (a) repo/tag → release secrets: tag-only (release and trial tags, DC10; a trial
  never creates a release),
  `release` environment limited to `v*.*.*` tags with the user as reviewer, admin-only tag
  creation, secrets only in a separate job with no caches and no build of untrusted code, step-level
  secret env, no context interpolation in `run:`, SHA-pinned actions; (b) package scripts as root:
  boot volume only, `bash -p` prologue with fixed PATH, self-contained, folder ownership checked
  before writing or removing, no symlinks followed, fail closed on launchd ambiguity; (c) the helper
  via sudo: EUID check, same rules; (d) the page: static, no third-party content, no overclaiming.
- A leaked Developer ID key lets someone sign malware in the user's name: keys only in encrypted
  secrets, decoded to mode-600 temp files and deleted with the keychain after the job; a
  Developer-role notary key; `docs/RELEASING.md` covers revocation.
- Authenticity for users rests on the Developer ID signature plus the published Team ID; SHA256SUMS
  is described as integrity only. Build attestations are a follow-up.

## Risks

| Risk | Mitigation |
|---|---|
| First notarization fails (secrets, identity names, new team) | Trial tag run (DC10) before the first release tag; RELEASING.md recovery steps |
| A trial tag left behind, or mistaken for a release | No release is ever created from it; `releases/latest` unaffected; RELEASING.md says to delete it; the tag-shape check rejects anything that is neither kind |
| `x86_64-apple-darwin` is Rust Tier 2; `macos-15-intel` is GitHub's last Intel image and will retire | Intel CI leg runs the suite natively until retirement; release checks the lipo set; Intel manual test when a Mac is available; on retirement, drop the leg and note it |
| Runner image drift changes Xcode / `notarytool` | release pinned to `macos-26`, tool versions logged |
| OS contract test fails on one runner image only | bead + per-image skip with the bead id; never silent |
| macOS Background Items keeps a stale entry after the path change | H3 checks Login Items shows one entry, named for the Developer ID holder |
| DA-8 wrong (legacy daemon needs approval) | first manual install reveals it; page and Conclusion text change |
| Moving functions into `common.sh` silently weakens today's script tests | `function_body` re-pointed at `common.sh`, every existing assertion kept, a test that the source scripts no longer define the moved functions (§2) |
| A tag pushed before CI on `main` finishes fails the release's CI-passed check | RELEASING.md: tag only after CI on `main` is green; the check names the commit and says to re-run after CI passes |

## Testing

- Rust: the hint string change (`src/types.rs:89` and its three test copies); existing 100% gate.
  The binary path itself is pinned in `tests/scripts.rs` against the plist.
- Scripts (`tests/pkg_scripts.rs`, same style as `tests/scripts.rs`): syntax, shellcheck, strict
  mode, absolute tools; constants match `PRODUCTION`; root-run files start with `#!/bin/bash -p`
  and set the fixed PATH; assembled root-run files contain no `source`/`.` lines and the
  `common.sh` bodies verbatim; every package-script message starts with `fseventsd-watchdog:`;
  preinstall and uninstall reject `$3` other than `/` before any launchctl call (a static check
  that the `$3` test comes before the first `launchctl`, `rm` or `pkgutil` line; whole-script runs
  are not used, because the fixed-PATH prologue would reach the real tools; any test that does run
  a script first asserts euid != 0); the uninstall helper refuses unknown arguments and picks
  package mode only from `--package`; the uninstall package's `postinstall` and the installed
  helper are the same body differing only in the last `main` line, and neither references
  `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` or `$0`'s folder as something to
  run; preinstall
  refuses each kind of bad folder and odd destination before any launchctl call (function harness
  with fake `stat`/`launchctl`, never real commands); three-way launchd status and fail-closed
  waits; postinstall treats `--check` failure as a warning and bootstrap failure as an error with
  the Login Items sentence; the helper refuses when EUID is not 0; uninstall plans only checked
  paths, boots out by path only when the plist was planned, removes itself last, forgets the
  install receipt, keeps log and lock; old-location cleanup rejects symlinks; shared sequences
  identical in source and package forms; the moved-function tests from `tests/scripts.rs` run
  against `common.sh` (§2); shellcheck passes on the assembled files.
- Package build (`tests/pkg_build.rs`, macOS only, no install): run `scripts/build-pkg.sh`
  unsigned into a per-test temp directory, using the binary `cargo test` already built
  (`env!("CARGO_BIN_EXE_fseventsd-watchdog")`; single-architecture is fine, the release checks the
  universal set); expand with `pkgutil --expand`; assert from `lsbom` the exact payload paths,
  owners and modes, with every directory entry in the BOM listed (`.` 0755, folders
  0755/0755/1755, files as §3, nothing else); scripts present,
  executable and self-contained; both Distributions have min OS 15.0, both architectures, the
  boot-volume-only `domains`, the panes (no licence pane on the installer), titles.
- Workflows: tests parse `release.yml`, `ci.yml` and `pages.yml` with a YAML parser added as a
  dev-dependency (a maintained one such as `yaml-rust2`, not the archived `serde_yaml`; the shipped
  binary stays `libc`-only) and assert: every `uses:` pinned
  to a 40-hex SHA; explicit `permissions`; release has only a tag-push trigger (no
  `workflow_dispatch`, no `pull_request`), the tag-kind check runs before any other step and gates
  `sign`, a trial run uploads artifacts with `retention-days: 7` and has no release step,
  secrets only in the `sign` job and only in step-level `env:`, no `actions/cache`/rust-cache, no
  `${{ github.`/`${{ steps.`/`${{ inputs.` inside `run:`, the draft flag, `--notes-file`, the
  verification commands, `if: always()` cleanup deleting keychain and key files,
  `persist-credentials: false` on every checkout, the build job's `actions: read`, the CI-passed
  check's `event=push`/`branch=main`/`head_sha` filter, the annotated-tag check, the release build
  before `cargo test`, `sign` with `contents: read` and the draft release only in `publish`, the
  SHA-256 print; `pages.yml` is
  dispatch-only or gated on `PAGES_ENABLED`.
- Page: a test checks the download URL and button text, the direct uninstall-package URL, the
  source link, the required sections by `id` (including `install-failed`, `updating`, `uninstall`,
  the Team ID verify command, the Atom feed link), that every `#id` linked from the panes and
  script messages exists, and that no external
  script/font/tracker URL appears.
- Manual (the user, H3): fresh install; upgrade over the current source install (old
  `/usr/local/libexec` copy removed, Login Items shows one entry named for the Developer ID holder);
  reinstall the same version; uninstall package; Terminal uninstall; `--check` OK. On Apple silicon
  macOS 26 at least; Intel and macOS 15 when available.

## Delivery

Three pull requests, each passing DoD 7 on its own:

- **PR A — location move and uninstaller:** §1, §2, the helper and `pkg/uninstall-helper.sh`, source
  script changes and their tests.
- **PR B — packaging and release:** `pkg/` scripts, `scripts/build-pkg.sh`, `release.yml`, CI
  additions, `rust-toolchain.toml`, `docs/RELEASING.md`, their tests.
- **PR C — page and docs:** `site/`, `pages.yml`, LICENSE, Cargo metadata, README rewrite, the H2
  content-review list.

DoD 8 is user acceptance after PR B (and C for the page) are merged, since the release workflow
requires the tagged commit to be on `main`.

## Definition of Done

1. Binary path moved (DC7) everywhere; old location cleaned; uninstall helper installed by both
   routes; all existing tests updated; 100% gate.
2. `pkg/` scripts, `scripts/build-pkg.sh` and their tests; unsigned packages build in CI.
3. `release.yml` (release and trial tags), `pages.yml`, CI matrix and shellcheck enforcement,
   `docs/RELEASING.md`.
4. `site/index.html` with the content in §8 and its test.
5. LICENSE, Cargo metadata, README rewrite.
6. Content-review list (with secret-scan result) delivered to the user before the repo goes
   public.
7. `cargo fmt --check`, clippy `-D warnings`, `cargo test`, coverage gate, shellcheck pass; CI green
   on all runners.
8. Acceptance (user): a successful trial-tag run (H1), then a tagged draft release whose packages pass `spctl` as Notarized Developer ID;
   the user installs it on their Mac (H3 checklist), `--check` prints OK, then publishes; the page
   is live and its Download button fetches that package.

## Human checkpoints

- H1. Before the release workflow is first run: the user creates certificates, the Developer-role
  API key, secrets, variables, the `release` environment and the tag ruleset
  (`docs/RELEASING.md`), then pushes a trial tag, approves the run, tries the package and deletes
  the tag (DC10).
- H2. Content review list → the user decides → the user makes the repo public.
- H3. First draft release → the user installs and tests it (Testing, Manual). The draft stays
  unpublished until the page is live (user decision 2026-12-13: the installer panes link to it).
- H4. The user enables Pages with "GitHub Actions" as the source, sets `PAGES_ENABLED=true`, and
  runs `pages.yml` once by hand so the page is live (after H3's testing); then publishes the
  draft (`docs/RELEASING.md` part 7).

## Builder's calls (settled during the builder check)

- Source installs also install the uninstall helper; all three uninstall routes remove it
  (keeps D-G6: same files either way).
- The page names no release version, hash or workflow run; it links to Releases and the release
  workflow's runs, so a release never needs a `site/` commit.

## Left to the builder

The exact assembly mechanism for self-contained scripts (§2), Installer pane and page wording within
§3, §4 and §8, styling, and the work-unit split within each PR.

## Follow-ups (not in this project)

- A minimal companion app with `AssociatedBundleIdentifiers` so System Settings shows the product
  name instead of the developer's name (DTS-suggested; mixed reports).
- Build provenance attestations (`actions/attest`).
- Homebrew cask.
- Per-user notifier (watchdog spec C5).
- `oxk.76` (installer finds cargo in Homebrew rustup) stays relevant for source installs.

## Revision history

- Round 1 of the design review gate (2026-12-12): all six asked for revision. Blockers fixed:
  failed-install guidance on the page, README and Installer panes with a fixed message prefix (PM,
  UX, Designer); every root-run file on a user's Mac is self-contained, with a no-`source` test (CTO,
  Architect); boot-volume-only installs and `$3` refusal (Security). Minors folded in: shared stop,
  start and cleanup sequences with an `AS_ROOT` prefix; exact payload folder modes (1755 for
  PrivilegedHelperTools); uninstall helper contract (EUID, `$3`, removes itself last); uninstall
  package Distribution and panes; Read Me instead of a licence pane; Conclusion and page check
  without Terminal; upgrade, Hixie and older-source-install notes; build/sign job split, no caches,
  step-level secrets, no context interpolation, pinned image and toolchain, CI-passed check, dry run,
  fetch-depth, both Rust targets; RELEASING.md additions (Developer-role key, environment tag
  limit, tag ruleset, annotated tags, version bump, bad draft or release, expiry); Team ID and
  verify command on the page, SHA256SUMS as integrity only; H2 covers refs and a secret scan;
  shellcheck enforced in CI; contract-test per-image policy; `pages.yml` gated; build-pkg output
  directory; three-PR delivery; Risks section.
- Revision 3 (design review round 2, 2026-12-12): round 2 approved by PM, UX and CTO; Designer,
  Architect and Security shared one blocker: the `workflow_dispatch` dry run could not reach the
  tag-limited `release` environment (rests on DA-4). Clarified with the user (Decision 10 → "10B",
  restatement confirmed): the dry run is now a trial tag (DC10), `workflow_dispatch` removed, DA-4
  updated, Risks, Testing, DoD 3 and H1 follow. Minors folded
  in: "Show All Logs" in the Installer Log steps; a next step in every preinstall message; failure
  guidance on the uninstall package's Welcome pane; the page URL in the panes, the hint and
  messages; identity-name format example; direct uninstall-package link and its test; separate
  `<h2>` parts with stable ids; `--version`, Atom feed and update notes on the page; the notice may
  reappear on upgrade; "Not sure you need it?" pointer; Hixie wording (only his plist is replaced);
  run-log wording, and the sign job prints package SHA-256s; UI-FLOWS table; helper renamed
  `pkg/uninstall-helper.sh` with explicit `--package` mode and refusal of unknown arguments;
  per-script `die`/`step`, `${AS_ROOT:+"$AS_ROOT"}`; test plan for moving functions into
  `common.sh`; constant paths in root scripts, `--check` under `env -i`; `require_plain_file` on
  the helper; `scripts/uninstall.sh` forgets the receipt; staging root `.` pinned 0755 and every
  BOM directory asserted; build-pkg tests use the cargo-built binary; whole-script `$3` tests
  guarded by stub tools; YAML parser as a dev-dependency; shellcheck on assembled files;
  `rust-toolchain.toml` components and targets, used by `ci.yml`; `persist-credentials: false`,
  explicit `actions: read`, CI-passed check filtered by push/main/head_sha, annotated tag
  re-fetched; environment-only secrets, optional `publish` job; tag ruleset also blocks moving
  tags, `main` protected, fork-PR workflow approval; H2 covers Actions logs and artifacts, issues
  and PRs, commit emails; README "first release coming"; H4 runs `pages.yml` once; two new Risks
  (the `common.sh` refactor, tagging before CI is green).
- Revision 4 (design review gate occurrence 2, round 1, 2026-12-12): five approved; the Architect's
  blocker (the uninstall package's "two-line wrapper" contradicted the self-contained rule; the
  Designer and Security rated it minor/nit) escalated as disputed. The user chose to accept the
  design with the fix and no further review round ("just accept it as-is with those fixes. No need
  to review again after the fix"). Fixed: the uninstall package's `postinstall` is the assembled
  helper body itself (§4). Minors folded in: hint leads with sudo; postinstall `--check` policy
  stated as a deliberate difference; version in the Installer title and receipt; release binary
  built before `cargo test`; annotated-tag check in `build`; `publish` job mandatory and `sign`
  read-only; check the SHA before approving and immutable releases (RELEASING.md); static `$3`
  checks instead of stub-PATH whole-script runs; maintained YAML parser; trial run moved from
  DoD 3 to DoD 8; `dist/` in `.gitignore`. Remaining minors and nits are BEADS follow-ups.
