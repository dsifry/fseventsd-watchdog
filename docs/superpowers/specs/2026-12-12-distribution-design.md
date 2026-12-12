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
  route-neutral: "the watchdog must run as root; reinstall it from the project page or README".
  The three test copies of the string change with it.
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
- `scripts/uninstall.sh` removes the new and old binary locations, the helper, plist and temps
  (each planned only if its parent chain passes the check); keeps log and lock as today.
- README, plist comment and `tests/scripts.rs` path checks follow.

### 2. Shared root-side logic and self-contained installed scripts

- `pkg/lib/common.sh` is the single source of the root-side logic: the helpers `query_job`
  (0/113/other), `job_loaded_or_die`, `wait_until_unloaded` (70 s), `require_root_only_dir`,
  `require_root_only_parents`, `require_file_or_absent`, and the sequences `stop_job` (bootout by
  plist path if the plist is planned/checked, else by label; then wait; fail closed — folds in
  `oxk.82`), `start_job_and_wait_for_start_line`, `remove_old_location`, `plan_removal`,
  `planned`. Commands that need root go through a prefix variable `AS_ROOT` (`/usr/bin/sudo` in the
  source scripts, empty in root-run scripts), so one body serves both.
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

### 3. Install package `fseventsd-watchdog.pkg`

- **Payload** (`pkgbuild --root`, `--ownership recommended`, `--install-location /`), staged with
  exact modes so Installer never changes existing folders: `/Library` 0755, `/Library/LaunchDaemons`
  0755, `/Library/PrivilegedHelperTools` 1755 (all root:wheel); files
  `/Library/PrivilegedHelperTools/fseventsd-watchdog` (root:wheel 0755),
  `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` (root:wheel 0755, §4) and
  `/Library/LaunchDaemons/local.fseventsd-watchdog.plist` (root:wheel 0644).
- **Boot volume only:** the Distribution has
  `<domains enable_localSystem="true" enable_anywhere="false" enable_currentUserHome="false"/>`,
  so Installer offers no other destination.
- **preinstall** (root, no terminal):
  1. If `$3` is not `/`, exit 1: "fseventsd-watchdog: this package installs only on the startup
     disk." (Defence in depth for `installer -target`.)
  2. Root-only check of `/`, `/Library`, `/Library/PrivilegedHelperTools` (if present),
     `/Library/LaunchDaemons`; destinations must be regular files or absent, never symlinks. Any
     failure: one prefixed sentence naming the folder and the problem, exit 1; nothing is written.
  3. `stop_job` (§2); unknown launchd status or timeout: exit 1.
- **postinstall:**
  1. `start_job_and_wait_for_start_line`. Bootstrap failure: print "fseventsd-watchdog: macOS did
     not start the watchdog. If you turned it off in System Settings > General > Login Items &
     Extensions, turn it on and open this installer again." and exit 1 (Installer shows failure;
     files stay; nothing is running — same as a source install that failed at that step).
  2. Run `<binary> --check`; a non-zero result or no start line within 10 s is logged as a prefixed
     warning only; exit 0 (same policy as the source installer).
  3. `remove_old_location` (§1 rule).
- **Distribution** (`productbuild --distribution`): title "fseventsd-watchdog",
  `allowed-os-versions` min 15.0, `hostArchitectures` arm64,x86_64, the `domains` element above,
  and three panes:
  - *Welcome:* what gets installed (three files), that it runs as root, the "Background Items
    Added" notice naming the developer, that it upgrades an existing install, and **"If Installer
    says the installation failed"**: turn the item on in Login Items & Extensions, then open the
    installer again; for the reason, choose Window > Installer Log and search for
    `fseventsd-watchdog:`.
  - *Read Me* (not a licence pane, so no Agree sheet): "Free software under the GNU GPL v3 or
    later" with the source link.
  - *Conclusion:* how to check it works without Terminal (Activity Monitor, All Processes, shows
    `fseventsd-watchdog`), and with Terminal (how to open it, that the password is not shown while
    typing, the command, and what an `OK` result looks like); what to do if it does not say OK;
    how to uninstall.
- Installing the same or a newer version over an existing install upgrades in place. A failure
  after preinstall's stop leaves the watchdog stopped (fail closed); the Welcome text and page say
  to fix the cause and run the installer again. Downgrades are allowed (no version gate; see
  `docs/RELEASING.md` for withdrawing a bad release).

### 4. Uninstall

- `pkg/uninstall.sh`, assembled self-contained (§2), root-run prologue. Contract:
  - Refuses unless EUID is 0: "fseventsd-watchdog: run this with sudo."
  - When run as a package script, acts only if `$3` is `/` (else exit 1, as §3).
  - `plan_removal` of the binary (new and old locations), plist, temps and the helper itself;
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
  installation") and a Conclusion pane (what was removed, that the log and lock folder are kept and
  why, that the Login Items entry may linger until macOS tidies it). Signed and notarized like the
  installer.
- `scripts/uninstall.sh` (source users) keeps its user-side guards and uses the same `common.sh`
  sequences.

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

- Triggers: push of a tag `v*.*.*`, and `workflow_dispatch` with a `dry_run` input (sign and
  notarize, no release) for checking secrets before the first tag. No `pull_request` trigger.
  Top-level `permissions: {}`; per-job grants only.
- **Job `build`** (no environment, no secrets, no caches), on a pinned image (`macos-26`; prints
  `sw_vers` and `xcodebuild -version`):
  1. Checkout with `fetch-depth: 0`. For a tag: assert tag = `v` + `Cargo.toml` version, the commit
     is on `main`, and `ci.yml` succeeded for that commit (GitHub API). Context values reach
     scripts only through `env:`, never `${{ }}` inside `run:`.
  2. Toolchain from `rust-toolchain.toml` (a pinned version) with both targets added;
     `cargo test --locked`; build `aarch64-apple-darwin` and `x86_64-apple-darwin` with
     `--release --locked` and `MACOSX_DEPLOYMENT_TARGET=15.0`; `lipo -create`; assert the set of
     `lipo -archs` is {arm64, x86_64}. Upload the unsigned universal binary as an artifact.
- **Job `sign`** (`needs: build`, `environment: release`, `permissions: contents: write`, no caches,
  no third-party actions except pinned checkout and artifact download):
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
     `xcrun stapler validate`, `spctl -a -vv -t install` (accepted, Notarized Developer ID).
  6. Unless dry run: `shasum -a 256` → `SHA256SUMS`; release notes from
     `git tag -l --format='%(contents)'` into a file; create a **draft** release with the two
     packages and `SHA256SUMS` under fixed names (`--notes-file`).
  7. `if: always()`: delete the keychain, the decoded key files, and restore the keychain search
     list.
- Secrets: `DEVELOPER_ID_APP_P12_BASE64`, `DEVELOPER_ID_APP_P12_PASSWORD`,
  `DEVELOPER_ID_INSTALLER_P12_BASE64`, `DEVELOPER_ID_INSTALLER_P12_PASSWORD`,
  `NOTARY_KEY_P8_BASE64`, `NOTARY_KEY_ID`, `NOTARY_ISSUER_ID`. Variables: `DEVELOPER_ID_APP_NAME`,
  `DEVELOPER_ID_INSTALLER_NAME`, `DEVELOPER_TEAM_ID`.
- `docs/RELEASING.md`, step by step for the user:
  - create both Developer ID certificates and export the .p12s; create a **Developer-role** team
    API key; add secrets and variables;
  - create the `release` environment with the user as required reviewer and deployment limited to
    tags `v*.*.*`; add a tag ruleset so only admins create or delete `v*` tags;
  - a `workflow_dispatch` dry run before the first tag (new teams can get "Team is not yet
    configured for notarization");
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
  missing" skip into a failure.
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
- Content, top to bottom:
  1. One sentence on the problem, one on the fix; a button **"Download installer (.pkg, macOS 15 or
     later)"** →
     `https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/fseventsd-watchdog.pkg`;
     under it "Apple silicon and Intel · free and open source (GPL-3.0)", links to the source and
     to all releases (fallback if the link breaks).
  2. "Is this you?" — how to see fseventsd's memory in Activity Monitor; the supported symptoms only
     (memory and swap filling, high CPU, a stalled Mac; DA3). If fseventsd is a few MB, you don't
     need this.
  3. What it does and never does (from README "What it does"): restarts only the system fseventsd,
     only on the warning or over 1 GiB twice, at most once per 15 minutes; no network, no settings.
     Installing replaces Hixie's fseventsd watchdog if it is installed (same launchd name).
  4. "It runs as root — why you can trust it": open source; signed with Developer ID (Team ID
     shown) and notarized, with what notarization is and is not; how to verify a download
     (`pkgutil --check-signature ~/Downloads/fseventsd-watchdog.pkg` shows that Team ID); "built
     and signed by GitHub Actions; the run logs are public" (link to the release workflow's runs);
     `SHA256SUMS` on each release checks the download arrived intact; what gets installed.
  5. What you'll see: Installer, password, the "Background Items Added" notice naming the
     developer; turning the item off stops the watchdog, and it must be turned back on before
     reinstalling.
  6. Check it's working: Activity Monitor (no Terminal), or the Terminal command with how to open
     Terminal, the hidden password, and an `OK` example. **If the install fails:** the Welcome-pane
     steps (Login Items, Installer Log, search `fseventsd-watchdog:`). **Updating:** download and
     open the latest installer; it upgrades in place and also replaces a source install; watch the
     Releases page for new versions. **Uninstall:** the uninstall package or Terminal command, what
     is kept and why; older source installs use the uninstall package or `scripts/uninstall.sh`.
     What a restart costs (Time Machine deep scan); when to uninstall (Apple ships a fix).
  7. Footer: not affiliated with Apple; links to forum thread 849819 and the write-ups.
- Accessibility: semantic headings, visible focus, sufficient contrast, link and button text that
  says where it goes, works without CSS.

### 9. Repository changes

- `LICENSE` (GPL-3.0 text), `license = "GPL-3.0-or-later"` and `repository` in `Cargo.toml`, a
  licence line in the README and page; `rust-toolchain.toml` pinning the toolchain.
- README: a top "Install" section for the download route; "Build from source" for the source route;
  "Signed and notarized releases" for the package route while keeping the build-yourself trust note
  for source users; checking, troubleshooting a failed install, updating and uninstalling for both
  routes (same content as page §8.6).
- Content review before going public (H2): list what becomes public — `docs/`, `.beads/`, all
  branches and tags, `refs/pull/*` (cannot be deleted by the owner), and whether the beads Dolt sync
  would push `refs/dolt/data` to the public remote — plus a secret scan (gitleaks) over all refs and
  history with its result. Nothing is deleted or rewritten without the user's answer.

### Security summary

- Trust boundaries: (a) repo/tag → release secrets: tag-only (plus reviewer-gated dry run),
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
| First notarization fails (secrets, identity names, new team) | `workflow_dispatch` dry run before the first tag; RELEASING.md recovery steps |
| `x86_64-apple-darwin` is Rust Tier 2; `macos-15-intel` is GitHub's last Intel image and will retire | Intel CI leg runs the suite natively until retirement; release checks the lipo set; Intel manual test when a Mac is available; on retirement, drop the leg and note it |
| Runner image drift changes Xcode / `notarytool` | release pinned to `macos-26`, tool versions logged |
| OS contract test fails on one runner image only | bead + per-image skip with the bead id; never silent |
| macOS Background Items keeps a stale entry after the path change | H3 checks Login Items shows one entry, named for the Developer ID holder |
| DA-8 wrong (legacy daemon needs approval) | first manual install reveals it; page and Conclusion text change |

## Testing

- Rust: the hint string change (`src/types.rs:89` and its three test copies); existing 100% gate.
  The binary path itself is pinned in `tests/scripts.rs` against the plist.
- Scripts (`tests/pkg_scripts.rs`, same style as `tests/scripts.rs`): syntax, shellcheck, strict
  mode, absolute tools; constants match `PRODUCTION`; root-run files start with `#!/bin/bash -p`
  and set the fixed PATH; assembled root-run files contain no `source`/`.` lines and the
  `common.sh` bodies verbatim; every package-script message starts with `fseventsd-watchdog:`;
  preinstall and uninstall exit 1 for `$3 = /Volumes/X` before any launchctl call; preinstall
  refuses each kind of bad folder and odd destination before any launchctl call (function harness
  with fake `stat`/`launchctl`, never real commands); three-way launchd status and fail-closed
  waits; postinstall treats `--check` failure as a warning and bootstrap failure as an error with
  the Login Items sentence; the helper refuses when EUID is not 0; uninstall plans only checked
  paths, boots out by path only when the plist was planned, removes itself last, forgets the
  install receipt, keeps log and lock; old-location cleanup rejects symlinks; shared sequences
  identical in source and package forms.
- Package build (`tests/pkg_build.rs`, macOS only, no install): run `scripts/build-pkg.sh`
  unsigned into a per-test temp directory; expand with `pkgutil --expand`; assert from `lsbom` the
  exact payload paths, owners and modes (folders 0755/0755/1755, files as §3); scripts present,
  executable and self-contained; both Distributions have min OS 15.0, both architectures, the
  boot-volume-only `domains`, the panes (no licence pane on the installer), titles.
- Workflows: tests parse `release.yml`, `ci.yml` and `pages.yml` and assert: every `uses:` pinned
  to a 40-hex SHA; explicit `permissions`; release has tag + `workflow_dispatch` triggers only,
  secrets only in the `sign` job and only in step-level `env:`, no `actions/cache`/rust-cache, no
  `${{ github.`/`${{ steps.`/`${{ inputs.` inside `run:`, the draft flag, `--notes-file`, the
  verification commands, `if: always()` cleanup deleting keychain and key files; `pages.yml` is
  dispatch-only or gated on `PAGES_ENABLED`.
- Page: a test checks the download URL and button text, the source link, the required sections
  (including "If the install fails", "Updating", the Team ID verify command), and that no external
  script/font/tracker URL appears.
- Manual (the user, H3): fresh install; upgrade over the current source install (old
  `/usr/local/libexec` copy removed, Login Items shows one entry named for the Developer ID holder);
  reinstall the same version; uninstall package; Terminal uninstall; `--check` OK. On Apple silicon
  macOS 26 at least; Intel and macOS 15 when available.

## Delivery

Three pull requests, each passing DoD 7 on its own:

- **PR A — location move and uninstaller:** §1, §2, the helper and `pkg/uninstall.sh`, source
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
3. `release.yml` (with dry-run mode), `pages.yml`, CI matrix and shellcheck enforcement,
   `docs/RELEASING.md`.
4. `site/index.html` with the content in §8 and its test.
5. LICENSE, Cargo metadata, README rewrite.
6. Content-review list (with secret-scan result) delivered to the user before the repo goes
   public.
7. `cargo fmt --check`, clippy `-D warnings`, `cargo test`, coverage gate, shellcheck pass; CI green
   on all runners.
8. Acceptance (user): a tagged draft release whose packages pass `spctl` as Notarized Developer ID;
   the user installs it on their Mac (H3 checklist), `--check` prints OK, then publishes; the page
   is live and its Download button fetches that package.

## Human checkpoints

- H1. Before the release workflow is first run: the user creates certificates, the Developer-role
  API key, secrets, variables, the `release` environment and the tag ruleset
  (`docs/RELEASING.md`), then runs the dry run.
- H2. Content review list → the user decides → the user makes the repo public.
- H3. First draft release → the user installs and tests it (Testing, Manual) → publishes.
- H4. The user enables Pages with "GitHub Actions" as the source and sets `PAGES_ENABLED=true`
  (after H3).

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
