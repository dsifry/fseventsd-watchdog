# Releasing fseventsd-watchdog

This is the maintainer's runbook for signed, notarized releases. A pushed
tag runs `.github/workflows/release.yml`, which builds the universal
binary, signs it, builds and signs both packages, notarizes and staples
them, and (for a release tag) creates a **draft** GitHub release. You test
the draft on a real Mac and publish it by hand.

Follow the parts in order the first time:

1. Make the repository public (part 1).
2. Set up Apple signing (part 2) and the GitHub settings (part 3).
3. Run a trial release (part 4).
4. Cut the release, test the draft and publish it (parts 5 to 7).

Parts 8 to 10 cover redoing and withdrawing a release, and certificate
and key expiry, rotation and revocation.

Examples use `0.2.0`; use your version. Where an example needs your own
values, it shows `TEAM-ID-PLACEHOLDER` (your ten-character Team ID) and
`DEVELOPER-NAME-PLACEHOLDER` (the name on your Developer ID certificates).
Commands assume you are in a clone of the repository with the GitHub CLI
(`gh`) logged in as a repository admin.

The workflow has three jobs:

- `build`: no keys. It decides the tag kind first: a release tag
  (`v1.2.3`) or a trial tag (`v1.2.3-dryrun.1`); any other tag stops the
  run before the signing keys are touched. It checks that the tag's
  version equals the `version` in `Cargo.toml`, that the commit is on
  `main`, that CI (`ci.yml`) passed on `main` for that commit, and that
  the tag is annotated. Then it builds the universal binary and runs the
  tests.
- `sign`: runs in the protected `release` environment, so it waits for
  your approval. It is the only job that sees the signing and notary
  keys, and it has a read-only token. A trial tag stops here and keeps
  the signed packages as a workflow artifact for 7 days.
- `publish`: release tags only. It creates the draft release from the
  existing tag. It has a write token but no keys. It never creates a
  tag: `gh release create --verify-tag` fails if the tag does not exist.

---

## 1. Make the repository public first

The repository **must be public** before the first trial tag is pushed
(decision 14 A).

1. Finish the content review of everything that becomes public (H2), and
   make sure `LICENSE` is on `main`.
2. Make the repository public: **Settings → General → Danger Zone →
   Change repository visibility → Public**.

Why: the `release` environment's required reviewer is the gate that keeps
the signing keys from running without your approval. On a private
repository, required reviewers on an environment need
**GitHub Enterprise**. Without it the approval gate does not exist, and any tag
push that matches would run the signing job unattended. Do not push any
`v*` tag while the repository is private.

---

## 2. Apple: certificates and the notary key

You need an Apple Developer Program membership. Only the Account Holder
can create Developer ID certificates.

### 2.1 Find your Team ID

1. Sign in at <https://developer.apple.com/account> and open
   **Membership details**.
2. Note the **Team ID**: ten capital letters and digits. Below it is
   `TEAM-ID-PLACEHOLDER`.

### 2.2 Create the two Developer ID certificates

You need two certificates: **Developer ID Application** (signs the
binary) and **Developer ID Installer** (signs the packages). For each one:

1. On your Mac, open **Keychain Access → Keychain Access menu →
   Certificate Assistant → Request a Certificate From a Certificate
   Authority**. Enter your email, leave CA Email empty, choose **Saved to
   disk**, and save the `.certSigningRequest` file. Apple accepts each
   request file once: a second upload fails with "The uploaded CSR file
   has already been used to generate another certificate", so make a
   new request file for each certificate.

   If Certificate Assistant says "The specified item could not be found
   in the keychain", select **login** → **My Certificates** in the
   Keychain Access sidebar, click an empty area of the list so that
   nothing is selected, and open Certificate Assistant again.
2. At <https://developer.apple.com/account/resources/certificates/list>,
   click **+**, choose **Developer ID Application** (the second time,
   **Developer ID Installer**). Apple shows the notice "Certificates are
   issued from the Developer ID G2 intermediary certificate authority
   (Sub-CA)…"; there is nothing to choose. Upload the request and
   download the `.cer` file.
3. Double-click the `.cer` file to add it to your login keychain.
4. Check that each certificate was issued by the G2 intermediary:

   ```sh
   security find-certificate -a -c "Developer ID Application" -p | openssl x509 -noout -issuer -enddate
   security find-certificate -a -c "Developer ID Installer" -p | openssl x509 -noout -issuer -enddate
   ```

   The issuer must be the G2 intermediary:
   `CN=Developer ID Certification Authority` with `OU=G2`. An issuer
   with `OU=Apple Certification Authority` is the older intermediary,
   which expires on 2027-02-01; after that date, packages signed with a
   certificate from it no longer install. Apple issues new certificates
   from G2 only, so this matters for a certificate you already had:
   create a new one (with a new request file). (`openssl x509` reads the
   first certificate of the list; if you have several, check the new one
   in Keychain Access.)

   In Keychain Access, the **Issued by** line shows only the common
   name, which is the same for both intermediaries. Double-click your
   new Developer ID Application (or Installer) certificate, expand
   **Issuer Name**, and read **Organizational Unit**: `G2` is current;
   `Apple Certification Authority` is the old intermediary, so replace
   the certificate. Do not read it from the **Developer ID
   Certification Authority** entry itself: its Issuer Name is Apple's
   root, whose Organizational Unit is also `Apple Certification
   Authority`, whichever intermediary it is.

Check that both identities are present, with their private keys:

```sh
security find-identity -v -p basic | grep "Developer ID"
```

You should see two lines, in this form:

```text
Developer ID Application: DEVELOPER-NAME-PLACEHOLDER (TEAM-ID-PLACEHOLDER)
Developer ID Installer: DEVELOPER-NAME-PLACEHOLDER (TEAM-ID-PLACEHOLDER)
```

The name in these lines is the name macOS shows in the "Background Items
Added" notice and in Login Items (for an individual account, your legal
name).

### 2.3 Export each certificate as a `.p12`

For each of the two certificates:

1. In **Keychain Access → login → My Certificates**, find the
   certificate and expand it to check that a private key is under it.
2. Select the certificate (not only the key), choose **File → Export
   Items**, format **Personal Information Exchange (.p12)**.
3. Save it as `app.p12` (Application) or `installer.p12` (Installer) in a
   private folder, for example `~/release-keys` (create it with
   `mkdir -m 700 ~/release-keys`).
4. Set a strong, unique export password. You will store it as a secret.

### 2.4 Create the notary API key (Developer role)

Notarization uses an App Store Connect API key, not your Apple ID
password.

1. Open <https://appstoreconnect.apple.com/access/integrations/api>
   (**App Store Connect → Users and Access → Integrations → App Store
   Connect API → Team Keys**). If asked, request access first.
2. Click **+** (Generate API Key), name it `fseventsd-watchdog notary`,
   and choose the **Developer** role. Do not use Admin: the Developer role
   is enough to notarize and limits the damage if the key leaks.
3. Download the key file (`AuthKey_<KEY ID>.p8`). Apple lets you download
   it **once**. Move it to `~/release-keys/notary.p8`.
4. Note the **Key ID** (in the key's row) and the **Issuer ID** (above
   the list).

Keep a backup of both `.p12` files, their passwords and the `.p8` in a
password manager. After part 3 they are needed only for rotation.

---

## 3. GitHub: the `release` environment and repository settings

### 3.1 Create the `release` environment

1. **Settings → Environments → New environment**, name `release`
   (exactly; the `sign` job names it).
2. **Required reviewers:** tick it and add yourself as the required
   reviewer. Leave **Prevent self-review** off, otherwise you cannot
   approve runs started by your own tag.
3. **Deployment branches and tags:** choose **Selected branches and
   tags**, click **Add deployment branch or tag rule**, choose **Tag**,
   and enter `v*.*.*`. This pattern matches both release tags and trial
   tags; the workflow itself rejects any other tag shape before signing.
4. Save the protection rules.

### 3.2 Add the secrets (environment secrets of `release`)

Store all seven as **environment** secrets of `release`, never as
repository secrets, so no other job can read them. `gh secret set` reads
the value from standard input, or prompts for it, so nothing lands in your
shell history:

```sh
base64 -i ~/release-keys/app.p12       | gh secret set DEVELOPER_ID_APP_P12_BASE64       --env release
gh secret set DEVELOPER_ID_APP_P12_PASSWORD       --env release   # prompts; paste the app.p12 export password
base64 -i ~/release-keys/installer.p12 | gh secret set DEVELOPER_ID_INSTALLER_P12_BASE64 --env release
gh secret set DEVELOPER_ID_INSTALLER_P12_PASSWORD --env release   # prompts; paste the installer.p12 export password
base64 -i ~/release-keys/notary.p8     | gh secret set NOTARY_KEY_P8_BASE64              --env release
gh secret set NOTARY_KEY_ID    --env release   # prompts; paste the Key ID
gh secret set NOTARY_ISSUER_ID --env release   # prompts; paste the Issuer ID
```

Run the `gh` commands from the repository clone, or add
`--repo dsifry/fseventsd-watchdog`.

### 3.3 Add the variables (environment variables of `release`)

The identity names must match the `security find-identity` output from
2.2 exactly, as Keychain Access shows them:

```sh
gh variable set DEVELOPER_ID_APP_NAME       --env release --body "Developer ID Application: DEVELOPER-NAME-PLACEHOLDER (TEAM-ID-PLACEHOLDER)"
gh variable set DEVELOPER_ID_INSTALLER_NAME --env release --body "Developer ID Installer: DEVELOPER-NAME-PLACEHOLDER (TEAM-ID-PLACEHOLDER)"
gh variable set DEVELOPER_TEAM_ID           --env release --body "TEAM-ID-PLACEHOLDER"
```

`DEVELOPER_TEAM_ID` is the ten characters in the brackets; the `sign` job
fails if it is not ten capital letters and digits. Check the result:

```sh
gh secret list --env release
gh variable list --env release
```

(`PAGES_ENABLED` is a separate repository variable for the project page.
The page and its deploy workflow, `.github/workflows/pages.yml`, arrive
with the project-page pull request. Turn on GitHub Pages, set
`PAGES_ENABLED` to `true` and get the page live before you publish the
first release: the installer's help links point at the page, so part 7
waits for it.)

### 3.4 Turn on immutable releases

**Settings → General → Releases:** tick **Enable release immutability**,
so the repository has immutable releases. Once a release is published,
its files cannot be swapped, and its tag cannot be moved or reused (and
cannot be deleted while the release exists). Even after the release is
deleted, its tag cannot be reused. Drafts stay editable until you
publish them.

### 3.5 Add a tag ruleset

So that only admins can create, move or delete release tags:

1. **Settings → Rules → Rulesets → New ruleset → New tag ruleset.**
2. Name `release tags`, **Enforcement status: Active**.
3. **Bypass list:** add **Repository admin** with bypass mode
   **Always** (not "For pull requests only"; otherwise your own tag
   pushes and the `git push --delete` steps below are blocked).
4. **Target tags → Add target → Include by pattern:** `v*`.
5. Tick **Restrict creations**, **Restrict updates** and **Restrict
   deletions**. Also tick **Block force pushes**.
6. Create the ruleset.

### 3.6 Protect `main`

**Settings → Rules → Rulesets → New ruleset → New branch ruleset**
(or a classic branch protection rule), target the default branch `main`,
active, with:

- **Require a pull request before merging.**
- **Require status checks to pass**, with these required status checks
  (the job names from `ci.yml`; each appears after it has run once):
  `test (macos-latest)`, `test (macos-15)`, `coverage` and `package`.
  `test (macos-15-intel)` still runs on every pull request and push to
  `main`, but is not a required check: Intel runners are scarce, and a
  pull request should not wait for one. A release still needs the whole
  `ci.yml` run on `main` to pass, Intel included, because `release.yml`
  checks the run's conclusion.
- **Block force pushes** (no force-push to `main`).
- **Restrict deletions.**

### 3.7 Require approval for workflows from forks

**Settings → Actions → General → Approval for running fork pull request
workflows from contributors:** choose the option that requires approval
for all external contributors (at least for first-time contributors). A
pull request from a fork then runs CI only after you approve it. Never
approve a run whose changes you have not read.

---

## 4. The trial run (before the first release)

Run a trial before the first release and after any change to the
certificates, the notary key or the signing steps. New teams can get
"Team is not yet configured for notarization" from Apple; the trial finds
this, and any mistake in the secrets or identity names, without creating
a release.

A trial tag is `v<version>-dryrun.N`, where `<version>` is the version
already in `Cargo.toml` on `main`. It goes through the same version,
approval and CI-passed checks as a release tag, signs, notarizes and
verifies, and creates **no** GitHub release.

**Verify only: do not install the trial package.** The first real install
is the upgrade test of the draft release (part 6).

1. Make sure `main` already has the new version and CI on `main` is
   green for its newest commit:

   ```sh
   git switch main
   git pull --ff-only
   grep '^version' Cargo.toml                  # version = "0.2.0"
   git rev-parse HEAD
   gh run list --workflow ci.yml --branch main --event push --limit 3
   ```

   The newest run must be for the commit `git rev-parse HEAD` printed and
   must show `completed success`. If it is still running, wait.

2. Create and push the annotated trial tag:

   ```sh
   git tag -a --cleanup=whitespace v0.2.0-dryrun.1 -m "Trial run for 0.2.0"
   git push origin v0.2.0-dryrun.1
   git rev-parse 'v0.2.0-dryrun.1^{commit}'     # note this commit SHA
   ```

3. Open **Actions → Release** and the run for `v0.2.0-dryrun.1`. When
   `build` has passed, `sign` waits for review. Before approving, check
   that the run's commit SHA is the one `git rev-parse` printed in step 2.
   The run page shows a short SHA; compare the full one with:

   ```sh
   gh run list --workflow release.yml --limit 3      # note the run ID
   gh run view <run ID> --json headSha
   ```

   If it differs, reject the run and find out why. Otherwise click
   **Review deployments**, tick `release`, and click **Approve and
   deploy**.

4. Wait for `sign` to finish. A step near the end prints "Trial run passed:
   signed and notarized; no release created; delete the tag (see
   docs/RELEASING.md)". `publish` is skipped.

5. Download the artifact (it is kept for 7 days):

   ```sh
   mkdir -m 700 ~/fsw-trial
   gh run list --workflow release.yml --limit 3      # note the run ID
   gh run download <run ID> -n fseventsd-watchdog-v0.2.0-dryrun.1-signed -D ~/fsw-trial
   ```

6. Verify both packages, without installing them:

   ```sh
   (cd ~/fsw-trial &&
     for p in fseventsd-watchdog.pkg Uninstall-fseventsd-watchdog.pkg; do
       pkgutil --check-signature "$p"
       spctl -a -vv -t install "$p"
       xcrun stapler validate "$p"
     done &&
     shasum -a 256 fseventsd-watchdog.pkg Uninstall-fseventsd-watchdog.pkg)
   ```

   The parentheses run the checks in a subshell, so your shell stays in
   the clone for the `git` commands in step 8.

   - `pkgutil --check-signature` shows "signed by a developer certificate
     issued by Apple for distribution", "Notarization: trusted by the
     Apple notary service", and `Developer ID Installer:` with your
     Team ID in brackets.
   - `spctl -a -vv -t install` shows `accepted` and
     `source=Notarized Developer ID`.
   - `xcrun stapler validate` shows "The validate action worked!".
   - The SHA-256 values match the ones the "Verify the packages" step
     printed in the `sign` job log.

7. Optional: double-click `fseventsd-watchdog.pkg` to look at the
   Installer panes (Welcome, Read Me), then click **Cancel**. Do not click
   Install. Do the same for the uninstall package if you like, and
   **cancel** it too.

8. Delete the trial tag, on GitHub and locally:

   ```sh
   git push --delete origin v0.2.0-dryrun.1
   git tag -d v0.2.0-dryrun.1
   rm -rf ~/fsw-trial
   ```

   A later trial for the same version uses `-dryrun.2`, then `-dryrun.3`.

### If the trial fails

Read the failed step's log. Messages that start with `fseventsd-watchdog:`
come from the workflow:

| Message | What to do |
|---|---|
| `tag … is neither a release tag (v1.2.3) nor a trial tag (v1.2.3-dryrun.1)` | Delete the tag; push one of the two shapes. |
| `tag … is version …, but Cargo.toml says …` | Delete the tag; tag the version in `Cargo.toml` on `main`. |
| `… is not on main; tag only commits on main` | Delete the tag; tag a commit on `main`. |
| `CI on main has not passed for …` | Wait until CI on `main` is green for that commit, then **Re-run all jobs** on the Release run (`gh run rerun <run ID>`). |
| `tag … is not annotated` | Delete the tag; create it with `git tag -a --cleanup=whitespace`. |
| `notarization of … ended with status …` | The step printed Apple's notarization log (`notarytool log`) right above this line. Fix what it names. "Team is not yet configured for notarization" means the team is not yet set up for notarization; waiting alone often does not fix it. Contact Apple Developer Programs Support (Development and Technical), then try again after they confirm. |
| `the universal binary has architectures: …` | The build did not produce both `arm64` and `x86_64`; check `rust-toolchain.toml` lists both targets. |
| `tag … no longer points at …` | The tag was moved after the push. Delete it and tag the intended commit again. |
| `tag … has an empty message; it is the release notes` | The message is empty or blank. Delete the draft if one exists and the tag; create the tag again with `git tag -a --cleanup=whitespace` and a message. |
| `the package contains AppleDouble ._ entries` | The package build picked up `._` files; fix `scripts/build-pkg.sh` or its inputs by pull request. |
| `the signed binary lacks the hardened runtime flag` | The App identity or `codesign` step is wrong; check `DEVELOPER_ID_APP_NAME`. |
| `… is not signed by team …` | `DEVELOPER_TEAM_ID` or `DEVELOPER_ID_INSTALLER_NAME` is wrong. |
| `the DEVELOPER_TEAM_ID variable must be the ten-character Team ID` | Fix the variable (3.3). |
| `Gatekeeper does not accept …` / `… is not a notarized Developer ID package` | Read the `spctl` output above it; usually a notarization or stapling problem. |

A failed `security import` or `codesign` usually means a wrong `.p12`
password or identity name (3.2, 3.3). If `rustup toolchain install`
fails on the `macos-26` image, stop: the workflow needs a fix first.

After fixing, delete the failed trial tag (step 8) and push the next one
(`v0.2.0-dryrun.2`). If the fix needs a code change, merge it to `main`
by pull request and wait for CI on `main` first.

---

## 5. Cutting a release

1. **Bump the version on `main` by pull request.** On a branch, set
   `version = "0.2.0"` in `Cargo.toml`, run `cargo build` so `Cargo.lock`
   follows, commit both, open a pull request, and merge it once the
   required status checks pass.

2. **Wait for CI on `main` to pass** for the merge commit, as in part 4
   step 1. Tag only after CI on `main` is green.

3. **Run a trial** (part 4) if this is the first release, or if the
   certificates, the notary key or the signing steps changed.

4. **Write the release notes and create the annotated tag.** The tag's
   message becomes the release notes; an empty or blank message (only
   spaces or newlines) fails the `publish` job. `--cleanup=whitespace`
   keeps Markdown headings: without it, `git tag` drops every line that
   starts with `#`.

   ```sh
   git switch main
   git pull --ff-only
   git tag -a --cleanup=whitespace v0.2.0 -F ~/release-notes-0.2.0.md
   git push origin v0.2.0
   git rev-parse 'v0.2.0^{commit}'     # note this commit SHA
   ```

5. **Approve the run.** In **Actions → Release**, open the run for
   `v0.2.0`, check the full commit SHA with
   `gh run view <run ID> --json headSha` against the one you tagged (the
   page shows only a short SHA), then click **Review deployments**, tick
   `release`, and click **Approve and deploy**.

6. **Wait for the draft.** `publish` creates a **draft** release named
   `fseventsd-watchdog 0.2.0` with `fseventsd-watchdog.pkg`,
   `Uninstall-fseventsd-watchdog.pkg` and `SHA256SUMS`. A draft is not
   public and does not change `releases/latest`, so the page's download
   link keeps pointing at the previous release until you publish.

---

## 6. Testing the draft on a real Mac (H3)

Download and check the draft's files:

```sh
mkdir -m 700 ~/fsw-0.2.0
gh release download v0.2.0 -D ~/fsw-0.2.0
(cd ~/fsw-0.2.0 &&
  shasum -a 256 -c SHA256SUMS &&
  for p in fseventsd-watchdog.pkg Uninstall-fseventsd-watchdog.pkg; do
    pkgutil --check-signature "$p"
    spctl -a -vv -t install "$p"
    xcrun stapler validate "$p"
  done)
```

Run it from the repository clone; the parentheses keep your shell there
for the `gh` and `git` commands in parts 7 and 8.

Expect the same results as in part 4 step 6, and the SHA-256 values in
`SHA256SUMS` must match those in the `sign` job log.

Then test on this Mac (Apple silicon, macOS 26 or later; repeat on an
Intel Mac and on macOS 15 when you have them). Install and uninstall by
double-clicking the packages, as a user would. Work through these steps
**in order**; the Mac ends with the watchdog installed.

1. **Step 1: upgrade over the existing install.** For the first release (0.2.0),
   this is the upgrade over the old-path source install that is already
   on this Mac (`/usr/local/libexec/fseventsd-watchdog`); for later
   releases, it is the upgrade over the previous release. Open
   `fseventsd-watchdog.pkg` and install. Then check:
   - macOS shows the "Background Items Added" notice, naming the
     Developer ID holder (`DEVELOPER-NAME-PLACEHOLDER`).
   - `ls /usr/local/libexec/fseventsd-watchdog` says "No such file or
     directory".
   - **System Settings → General → Login Items & Extensions** lists
     exactly one fseventsd-watchdog entry, named for the Developer ID
     holder.
   - `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check`
     prints `OK`.
   - `/Library/PrivilegedHelperTools/fseventsd-watchdog --version` prints
     `fseventsd-watchdog 0.2.0`.

2. **Step 2: reinstall the same version.** Open `fseventsd-watchdog.pkg` again
   and install. `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check`
   prints `OK`.

3. **Step 3: uninstall package.** Open `Uninstall-fseventsd-watchdog.pkg`
   and run it. Afterwards nothing is installed, and the log and lock folder are
   kept:

   ```sh
   ls /Library/PrivilegedHelperTools/fseventsd-watchdog \
      /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall \
      /Library/LaunchDaemons/local.fseventsd-watchdog.plist   # all: No such file or directory
   sudo launchctl print system/local.fseventsd-watchdog       # Could not find service
   ls -ld /var/log/fseventsd-watchdog.log /var/run/fseventsd-watchdog   # both still there
   ```

4. **Step 4: fresh install** (required). Open `fseventsd-watchdog.pkg` and
   install. `--check` prints `OK`.

5. **Step 5: Terminal uninstall.**

   ```sh
   sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall
   ```

   Afterwards nothing is installed and the log and lock folder are kept
   (the same checks as step 3).

6. **Step 6: install again.** Open `fseventsd-watchdog.pkg` and install.
   `--check` prints `OK`. The Mac now has the release installed.

7. **Step 7: approval check (DA-8).** Was any approval step needed beyond the
   "Background Items Added" notice (for example, turning the item on in
   Login Items before it ran)? If yes, **do not publish**. A published
   release is immutable, so fix it while it is still a draft: delete the
   draft and the tag (part 8.1), fix the Installer Conclusion pane
   (`pkg/resources/conclusion.html`) and the page's `#what-youll-see`
   text in a pull request, and tag again after it merges and CI on `main`
   is green.

If any step fails, do not publish; see part 8.1.

---

## 7. Publishing

Publish only when every step in part 6 passed **and**
the project page is live at <https://dsifry.github.io/fseventsd-watchdog/>.
The installer's help links (`#check`, `#install-failed`, `#uninstall`)
point there, so a release published earlier sends people who hit a
problem to a missing page. Until then, leave the release as a draft. Then:

```sh
gh release edit v0.2.0 --draft=false
```

(or open the draft on the **Releases** page and click **Publish
release**). With immutable releases on, the files and the tag are now
fixed. Check that the latest-download link serves the new package:

```sh
curl -sIL https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/fseventsd-watchdog.pkg | grep -i '^location'
```

The last `location` names `v0.2.0`. Then clean up with
`rm -rf ~/fsw-0.2.0`.

---

## 8. Redoing a release

### 8.1 A draft (not yet published)

A draft can be thrown away and redone with the same version:

```sh
gh release delete v0.2.0 --yes      # delete the draft
git push --delete origin v0.2.0     # delete the tag on GitHub
git tag -d v0.2.0                   # and locally
```

Fix the problem on `main` by pull request, wait for CI on `main`, and
create and push the tag again (part 5, steps 4 to 6). Deleting and
re-tagging is only for an unpublished draft.

### 8.2 A published release

A published release is immutable: its tag cannot be reused, even after
the release is deleted. To redo it, always bump the patch version
(`0.2.0` → `0.2.1`) on `main` by pull request and cut a new release
(part 5). If the published release is harmful, also withdraw it (part 9).

---

## 9. Withdrawing a published release

To withdraw a bad published release so that `releases/latest` (and the
page's download button) falls back to the previous good release:

- Delete it: `gh release delete v0.2.1 --yes`. The tag stays (and
  cannot be reused); keep it.
- Or, if you want to keep the page for the record, mark it as a
  pre-release: `gh release edit v0.2.1 --prerelease`. Pre-releases do not
  count as latest. If GitHub refuses because the release is immutable,
  delete it instead.

Then publish a fixed patch release (part 8.2). Keep in mind:

- Packages that people already downloaded stay signed and notarized, so
  they stay installable (until the Installer certificate expires, 10.1).
  Withdrawing only stops new downloads from the release page.
- The installer has no version gate, so users who installed the bad
  version can install the previous good release or the fixed one over it.
- Do not revoke a certificate to withdraw one release: revocation
  (part 10.3) affects everything signed with that certificate, including
  the watchdog already installed on users' Macs.

---

## 10. Expiry, rotation and revocation

### 10.1 When things expire

- **Developer ID certificates** (G2) are valid for one year and must be
  renewed every year. Check the dates (`-a` lists every match; after a
  renewal you have more than one of each, so also check in Keychain
  Access which is newest):

  ```sh
  security find-certificate -a -c "Developer ID Application" -p | openssl x509 -noout -subject -enddate
  security find-certificate -a -c "Developer ID Installer" -p | openssl x509 -noout -subject -enddate
  ```

  - The **binary** keeps running after the Application certificate
    expires, because it was signed with a secure timestamp.
  - **Installer packages** are different: Apple says a package signed
    with an expired Developer ID Installer certificate must be re-signed
    to install. Releases are immutable, so the old release's package
    cannot be re-signed in place. Before the Installer certificate
    expires, renew both certificates, replace the secrets (10.2), and cut
    a patch release signed with the new certificate, so the latest
    download keeps installing.
  - Set a calendar reminder now, two months before each certificate's
    end date, for: renew both certificates, update the secrets, run a
    trial, cut a patch release.
- **The App Store Connect API key** does not expire, but rotate it
  anyway when someone who saw it leaves, or every year or two.
- **Your Apple Developer Program membership** renews yearly. If it lapses,
  new notarizations fail.

### 10.2 Rotating a certificate or the notary key

To rotate a certificate (before it expires, or after a change of name):

1. Create a new certificate of the same type (2.2) and export it (2.3).
   You do not need to revoke the old one.
2. Replace the secrets (3.2) for that certificate, for example
   `base64 -i installer.p12 | gh secret set DEVELOPER_ID_INSTALLER_P12_BASE64 --env release`
   and its password. If the name in the identity changed, update
   `DEVELOPER_ID_APP_NAME` or `DEVELOPER_ID_INSTALLER_NAME` (3.3).
3. Run a trial (part 4) to prove the new certificate works.
4. Remove the old certificate from your keychain when the trial passes.

To rotate the notary key:

1. Generate a new key with the Developer role (2.4).
2. Replace `NOTARY_KEY_P8_BASE64`, `NOTARY_KEY_ID` and `NOTARY_ISSUER_ID`.
3. Run a trial (part 4).
4. Revoke the old key in App Store Connect (**Users and Access →
   Integrations → App Store Connect API**, the key's row, **Revoke**).

### 10.3 Revoking after a leak

If a `.p12`, its password, or the `.p8` may have leaked (or a secret
was exposed in a log):

1. **Notary key:** revoke it in App Store Connect at once. This does not
   affect any released package. Create a new one and replace the three
   notary secrets (10.2).
2. **Developer ID certificate:** a leaked Developer ID key lets someone
   sign malware in your name. Developer ID certificates cannot be revoked
   in the developer account; you ask Apple by email at
   product-security@apple.com. Know the effect first: any Developer ID
   software signed with a revoked certificate can no longer be installed,
   and no longer launches if it is already installed. Revoking the
   Application certificate may therefore stop the installed watchdog on
   every user's Mac. Do it in this order:
   1. Rotate: create new certificates (2.2, 2.3), replace the secrets
      (3.2, 3.3) and run a trial (part 4).
   2. Cut a new patch release signed with the new certificates (part 5)
      and publish it.
   3. Request revocation of the leaked certificate from
      product-security@apple.com.
   4. Tell users (release notes, README and page) to install the new
      release, because the old one will stop working.
3. **GitHub:** replace the leaked secrets in the `release` environment
   (3.2), review recent runs under **Actions** and the environment's
   deployment history for runs you did not approve, and check the tag
   ruleset and environment settings are unchanged.
4. Delete local copies of the old keys once the new ones work.
