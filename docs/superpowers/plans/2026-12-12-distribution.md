# fseventsd-watchdog Distribution Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. In this repo the execution method is chosen by the user from metaswarm's 3-option menu (CLAUDE.md).

**Goal:** Ship fseventsd-watchdog as a signed, notarized, CI-built `.pkg` (plus an uninstall `.pkg`) on GitHub Releases, with the binary moved to `/Library/PrivilegedHelperTools` for both install routes, and a static GitHub Pages project page.

**Architecture:** All root-side shell logic moves into one file, `pkg/lib/common.sh`. The source scripts (`scripts/install.sh`, `scripts/uninstall.sh`) source it at run time with `AS_ROOT=/usr/bin/sudo`. Every file that runs as root on a user's Mac (package `preinstall`/`postinstall`, the uninstall package's `postinstall`, the installed helper) is assembled by `scripts/assemble.sh`, which inlines `common.sh` into a template, so nothing is sourced at run time. `scripts/build-pkg.sh` stages the payload with exact modes and runs `pkgbuild`/`productbuild`. `release.yml` splits work across three jobs: `build` (no secrets), `sign` (environment `release`, read-only) and `publish` (draft release, no secrets). Shell is tested statically and through a function harness with fakes. Workflows are tested by parsing the YAML. The Rust change is one hint string.

**Tech Stack:** Rust 1.100.1 (pinned by `rust-toolchain.toml`), edition 2024, `libc` only in the shipped binary, dev-dependency `yaml-rust2 = "0.13"`; bash 3.2 (`/bin/bash`), shellcheck; `pkgbuild`, `productbuild`, `pkgutil`, `lsbom`; GitHub Actions (`macos-latest`, `macos-15`, `macos-15-intel`, `macos-26`); static HTML/CSS.

**Spec:** `docs/superpowers/specs/2026-12-12-distribution-design.md` (revision 4, accepted 2026-12-12). GitHub issue #3, BEADS `fseventsd-watchdog-oxk.74`. Section marks (§1–§9, DC*, DA-*, H*, DoD *) refer to the spec. **Where this plan and a Confirmed decision (DC1–DC10) disagree, the Confirmed decision governs** (CLAUDE.md Key Decisions).

**Plan review gate:** four rounds. The user accepted the plan after the round-4 fixes without a fifth round (Decision 16 A). Its user decisions: 13 A (old location), 14 A (public before the trial), 16 A (accept).

## Global Constraints

- Binary `/Library/PrivilegedHelperTools/fseventsd-watchdog`; helper `/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`; plist `/Library/LaunchDaemons/local.fseventsd-watchdog.plist`; label `local.fseventsd-watchdog`; log `/var/log/fseventsd-watchdog.log`; lock dir `/var/run/fseventsd-watchdog` (DC7, DC8).
- Old location removed by both routes: `/usr/local/libexec/fseventsd-watchdog` and `/usr/local/libexec/.fseventsd-watchdog.new` (DC7).
- Temp names: `/Library/PrivilegedHelperTools/.fseventsd-watchdog.new`, `/Library/PrivilegedHelperTools/.fseventsd-watchdog-uninstall.new`, `/Library/LaunchDaemons/.local.fseventsd-watchdog.new`.
- Missing `/Library/PrivilegedHelperTools` is created `root:wheel 1755`. `stat -f %Lp` prints `755` for it (verified on this Mac), so `require_root_only_dir` needs no change.
- Package id `io.github.dsifry.fseventsd-watchdog`; uninstall package id `io.github.dsifry.fseventsd-watchdog.uninstall`; codesign id `io.github.dsifry.fseventsd-watchdog` (DA-1).
- Output names `fseventsd-watchdog.pkg`, `Uninstall-fseventsd-watchdog.pkg`, `SHA256SUMS`; default output dir `dist/`.
- Payload modes: `.` 0755, `Library` 0755, `Library/LaunchDaemons` 0755, `Library/PrivilegedHelperTools` 1755, binary 0755, helper 0755, plist 0644, all `root:wheel` (`--ownership recommended`, `--install-location /`).
- Distribution: min OS `15.0`, `hostArchitectures="arm64,x86_64"`, `<domains enable_localSystem="true" enable_anywhere="false" enable_currentUserHome="false"/>`, title `fseventsd-watchdog <version>` / `Uninstall fseventsd-watchdog`, no licence pane (DC6).
- Root-run prologue, in order: `#!/bin/bash -p`, `set -euo pipefail`, `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, `IFS=$' \t\n'`, `umask 022`, `unset CDPATH`.
- Package-script message prefix `fseventsd-watchdog: `; page URL `https://dsifry.github.io/fseventsd-watchdog/`.
- Wait bounds: unload 70 s, start line 10 s; `launchctl print` 0 = loaded, 113 = absent, anything else = unknown (fail closed).
- AS_ROOT expansion is exactly `${AS_ROOT:+"$AS_ROOT"}`: `/usr/bin/sudo` in source scripts, empty in root-run scripts.
- Rust hint (`src/types.rs:89`): `the watchdog must run as root: run it with sudo, or reinstall it from https://dsifry.github.io/fseventsd-watchdog/`.
- Tags: release `^v[0-9]+\.[0-9]+\.[0-9]+$`, trial `^v[0-9]+\.[0-9]+\.[0-9]+-dryrun\.[0-9]+$` (DC10); trial artifact `fseventsd-watchdog-<tag>-signed`, `retention-days: 7`.
- Release runner `macos-26`; `MACOSX_DEPLOYMENT_TARGET=15.0`; targets `aarch64-apple-darwin`, `x86_64-apple-darwin`; `lipo -archs` set = {arm64, x86_64}.
- Secrets (environment `release` only): `DEVELOPER_ID_APP_P12_BASE64`, `DEVELOPER_ID_APP_P12_PASSWORD`, `DEVELOPER_ID_INSTALLER_P12_BASE64`, `DEVELOPER_ID_INSTALLER_P12_PASSWORD`, `NOTARY_KEY_P8_BASE64`, `NOTARY_KEY_ID`, `NOTARY_ISSUER_ID`. Variables: `DEVELOPER_ID_APP_NAME`, `DEVELOPER_ID_INSTALLER_NAME`, `DEVELOPER_TEAM_ID`; repository variable `PAGES_ENABLED`.
- Licence `GPL-3.0-or-later` (DC3); support macOS 15+, universal (DC6); first public version `0.2.0` (DA-6).
- Coverage: `cargo llvm-cov --fail-under-lines 100 --fail-under-functions 100 --fail-under-regions 100` (`.coverage-thresholds.json`). Shell, YAML and HTML are outside llvm-cov and are tested from `tests/`.
- `cargo fmt --all --check`; `cargo clippy --all-targets -- -D warnings`; `[dependencies]` stays `libc` only.
- Test layout (CLAUDE.md 1B): integration tests in `tests/*.rs`; shared integration-test helpers in `tests/support/mod.rs` (`mod support;` in each user; the module carries `#![allow(dead_code)]` because no single test crate uses every helper); production code is never named `*_tests.rs` or placed under `tests/`.
- Shellcheck: `shellcheck --shell=bash --severity=style -x`, run with the repo root as working directory. A test skips when shellcheck is missing **unless** `FSW_REQUIRE_SHELLCHECK=1`, in which case it fails.

### Safety rules (S1–S6): every task, every agent, every test

- **S1** Agents and tests never run `sudo`, `installer`, `scripts/install.sh`, `scripts/uninstall.sh`, or `launchctl bootstrap`/`bootout`. They never run an assembled `preinstall`/`postinstall`/helper as a whole script, never run anything as root, and never run the installed helper.
- **S2** Tests may *build* packages (`scripts/build-pkg.sh` unsigned, `scripts/assemble.sh`) into a per-test temp dir and *inspect* them (`pkgutil --expand`, `lsbom`, `pkgutil --check-signature`).
- **S3** Any test that executes a script, a shell function or the daemon first asserts `unsafe { libc::geteuid() } != 0` (helper `support::assert_not_root()`).
- **S4** Shell behaviour is tested through the function harness only. It copies named functions out of a file, replaces every system tool with a fake, and refuses to run if a copied line still contains `/` or `sudo` outside quotes. Constant paths come from the harness prelude and point into a scratch dir. A test needing order (e.g. the `$3` check before the first `launchctl`/`rm`/`pkgutil`) uses a static line-order check, never a whole-script run.
- **S5** Tests never touch (read, stat, write) `/var/run`, `/Library` or `/usr/local`, and never signal a process they did not spawn. The watchdog is installed and running on this Mac: nothing may signal it, boot it out or replace its files.
- **S6** No `--no-verify`, no force-push. Commit only inside the task's file scope.

## Review Focus

1. **Old copy in a folder others can change** (an Intel Mac where Homebrew owns `/usr/local/libexec`), or an old path that is a symlink or a directory. Expected: the upgrade still succeeds. The old copy is left in place with one message saying so, and nothing is followed. Test in Task A3 (`remove_old_location_leaves_unsafe_old_copy`).
2. **Source users have no package receipt.** `pkgutil --forget` prints `No receipt for 'io.github.dsifry.fseventsd-watchdog' found at '/'.` and exits 1 (observed on this Mac). Expected: uninstall finishes and exits 0. Any other `pkgutil` failure is one warning line, not a failed uninstall. Test in Task A4 (`forget_receipt_ignores_no_receipt`).
3. **Uninstall package opened where nothing is installed**, or opened a second time. Expected: exit 0 (Installer shows success), with a summary that says nothing was there to remove. Test in Task A4 (`uninstall_with_nothing_installed_succeeds`).
4. **Near-miss tag shapes** (`v0.2.0-rc.1`, `v0.2`, `v0.2.0.1`, `0.2.0`, `v0.2.0-dryrun.`, `v0.2.0-dryrun.1x`, a tag with a trailing newline, the empty string). Expected: the first `build` step fails with the exact spec message and `sign` never starts. Test in Task B5 (`tag_kind_step_classifies_tags`).
5. **Stale temp files from an interrupted earlier run** in either location (`.fseventsd-watchdog.new` under `/usr/local/libexec` or `/Library/PrivilegedHelperTools`, `.fseventsd-watchdog-uninstall.new`). Expected: install clears the new-location temps before copying. Uninstall plans and removes `BIN_TMP`, `PLIST_TMP` and `HELPER_TMP` through `plan_removal`. The old `/usr/local/libexec/.fseventsd-watchdog.new` is handled only by `remove_old_location`, on both routes (decision 13 A). Tests in Task A3 (`stale_temps_are_cleared_in_both_locations`) and Task A5 (`uninstall_plans_only_new_location_files`).

---

## File structure

```
pkg/lib/common.sh                 root-side logic + constants (sourced by source scripts, inlined elsewhere)
pkg/uninstall-helper.sh           template: installed helper / uninstall package postinstall
pkg/preinstall.sh  pkg/postinstall.sh   templates for the install package
pkg/distribution.xml  pkg/uninstall-distribution.xml   @VERSION@ templates
pkg/resources/{welcome,readme,conclusion}.html
pkg/uninstall-resources/{welcome,conclusion}.html
scripts/assemble.sh               template + common.sh -> self-contained root-run file
scripts/build-pkg.sh              builds both packages (never signs the binary, never installs)
scripts/install.sh  scripts/uninstall.sh   source route (now source common.sh)
.github/workflows/{ci,release,pages}.yml
rust-toolchain.toml  docs/RELEASING.md  LICENSE  site/index.html  site/style.css
tests/support/mod.rs              shared helpers + function harness (test-only)
tests/scripts.rs                  source scripts, plist, README (existing; re-pointed)
tests/pkg_scripts.rs              assembled/root-run scripts
tests/pkg_build.rs                build + inspect packages, panes, Distribution templates
tests/workflows.rs                YAML checks of all workflows + RELEASING.md
tests/repo.rs                     Cargo metadata, toolchain file, LICENSE
tests/site.rs                     the page
```

**Per-task gate:** every task ends green on `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` and the coverage command. Each task's named tests are a minimum. **Per-PR gate (DoD 7):** each PR passes, on its own, fmt, clippy, `cargo test`, coverage, shellcheck (with `FSW_REQUIRE_SHELLCHECK=1` locally) and CI green on every runner that `ci.yml` has *at that PR's head*. PR A runs on `macos-latest` only. PR B adds the three-image matrix. PR C and the C7 PR land after PR B, so they must be green on all three images plus `coverage` and `package`.

**Branches:** PR A is opened from `feat/distribution`, which already carries the spec and this plan. PR B is `feat/distribution-pkg` and PR C is `feat/distribution-site`. There is also a **fourth, small PR** (Task C7, `docs/readme-released`, after the first release is published), on top of the spec's three. Spec §9 says the coming-soon text lasts "until the first release is published", so it cannot ship in PR C. Each is branched from `main` once the previous PR merges, or stacked on the previous branch and rebased after its merge. Pushing and PR creation follow the user's chosen execution flow.

---

## PR A: LICENSE, location move, `common.sh`, uninstall helper, source-script changes (§1, §2, §4 helper, §9 licence)

### Task A0: LICENSE and Cargo metadata (DC3; moved here from PR C)

**PR:** A. **Depends on:** none. **Safety:** S1–S6. LICENSE must be on `main` before the repo goes public (H2) and before any tag (H1, H3). That is why this task sits in PR A, not PR C as the spec's Delivery section has it.
**Files:** Create `LICENSE` (verbatim `https://www.gnu.org/licenses/gpl-3.0.txt`) and `tests/repo.rs` (B4 extends it). Modify `Cargo.toml` (`license = "GPL-3.0-or-later"`, `repository = "https://github.com/dsifry/fseventsd-watchdog"`).

- [ ] **Step 1: Failing tests** (`tests/repo.rs`):
  - `license_is_the_gpl3_text`: contains `GNU GENERAL PUBLIC LICENSE`, `Version 3, 29 June 2007` and `END OF TERMS AND CONDITIONS`; 674 lines.
  - `cargo_metadata_names_licence_and_repository`: exactly those two values.
- [ ] **Steps 2–5:** FAIL; add the files; PASS; commit `chore: GPL-3.0-or-later licence and Cargo metadata`.

### Task A1: Route-neutral root hint

**PR:** A. **Depends on:** none. **Safety:** S1–S6.
**Files:** Modify `src/types.rs`, `src/types_tests.rs`, `src/restart_tests.rs`, `src/watchdog_tests.rs`.
**Interfaces — Produces:** `OsError::hint()` for EPERM/EACCES returns the Global Constraints hint string.

- [ ] **Step 1: Failing test.** In `src/types_tests.rs` `hints`, change `root_hint` to `Some("the watchdog must run as root: run it with sudo, or reinstall it from https://dsifry.github.io/fseventsd-watchdog/")`. Change `ROOT_HINT` in `src/restart_tests.rs:25` and `src/watchdog_tests.rs:30` to the same string.
- [ ] **Step 2:** `cargo test` → `hints` and the restart/watchdog hint tests FAIL.
- [ ] **Step 3:** Change the literal at `src/types.rs:89`.
- [ ] **Step 4:** `cargo test` and the coverage command → PASS. `tests/cli.rs` still finds `run with sudo`, which comes from `check.rs` `SUDO_HINT` and is unchanged.
- [ ] **Step 5:** Commit `feat: route-neutral root hint pointing at the project page`.

### Task A2: Move root-side logic into `pkg/lib/common.sh` (behaviour-preserving, folds in oxk.82)

**PR:** A. **Depends on:** none. **Safety:** S1–S6.
**Files:** Create `pkg/lib/common.sh`, `tests/support/mod.rs`. Modify `scripts/install.sh`, `scripts/uninstall.sh`, `tests/scripts.rs`.

**Interfaces — Produces (`pkg/lib/common.sh`, mode 0644, first line `# shellcheck shell=bash`, no shebang):**
- Shellcheck: the constants and globals sit in one top-level `{ … }` group. Its `readonly NAME="value"` lines stay unindented, so `constant()` still parses them. The group is preceded by `# shellcheck disable=SC2034  # each including script uses a subset`. The directive applies to the whole group, and it still works once the group is inlined mid-file. Line 2 of `common.sh` is `# shellcheck disable=SC2154  # AS_ROOT, REFUSAL and AGAIN are set by the including script`. It is the first directive before any command, so it applies to the whole file when `common.sh` is checked on its own. In assembled files it only covers the next command, which is harmless because the variables are defined there. `shellcheck -x` does not lint a sourced file (verified by the reviewer), so `common.sh` is shellchecked **directly** (`--shell=bash --severity=style`) from A2 on, as well as through the assembled files.
- Per-function directives, so standalone `common.sh` and every assembled file pass:
  - **SC2329:** every function that no other `common.sh` function calls gets `# shellcheck disable=SC2329  # not every including script calls it` on the line directly above its `name() {`. From the call matrix of `common.sh` and its includers (install.sh, uninstall.sh, preinstall, postinstall, helper), that set is: `require_file_or_absent`, `require_plain_file`, `plan_removal`, `stop_job` and `start_job_and_wait_for_start_line` (A2); `remove_old_location` (A3); `forget_receipt` (A4). For example, postinstall calls neither `stop_job` nor `plan_removal`, preinstall calls neither `start_job_and_wait_for_start_line` nor `remove_old_location`, and no root-run script calls `require_plain_file`. Functions only reached through another `common.sh` function (`path_exists`, `query_job`, `job_loaded_or_die`, `wait_until_unloaded`, `die_not_unloaded`, `require_root_only_dir`, `require_root_only_parents`, `planned`) need none.
  - **SC2034:** every assignment of `stopped`, `saw_start` or `old_removed` inside a function body has `# shellcheck disable=SC2034` on the line directly above it, because some includers never read them.
  - If shellcheck on an assembled file still reports SC2329 or SC2034 for another function or variable, add the directive by the same rule; the test below derives the set and does not hard-code it.
- Constants, moved verbatim from the scripts (still the old binary path in this task): `LABEL`, `BIN_DIR`, `BIN_DST`, `BIN_TMP`, `PLIST_DIR`, `PLIST_DST`, `PLIST_TMP`, `LOG_FILE`, `LOCK_DIR`, `UNLOAD_WAIT_SECONDS=70`, `START_WAIT_SECONDS=10`, `LAUNCHCTL_NO_SUCH_JOB=113`.
- Globals: `job_state="unknown"`, `launchctl_status=0`, `planned_files=":"`, `stopped=0`, `saw_start=0`.
- Functions moved word for word: `path_exists`, `query_job`, `job_loaded_or_die`, `wait_until_unloaded`, `die_not_unloaded`, `require_root_only_dir`, `require_root_only_parents`, `require_file_or_absent`, `require_plain_file`, `plan_removal`, `planned`. Three wording changes, all listed in the PR description:
  - In `job_loaded_or_die` and `die_not_unloaded`, `die` becomes `fail_closed`. Their text is unchanged.
  - In `require_file_or_absent`, `run this again` becomes `${AGAIN}`.
- New sequences:
  - `stop_job <unclear_before> <unclear_after> <unchanged>`: if `job_loaded_or_die "$1"`, then boot out with `${AS_ROOT:+"$AS_ROOT"} /bin/launchctl bootout system "${PLIST_DST}" || true` **only if `planned "${PLIST_DST}"`** (oxk.82). Then, if `job_loaded_or_die "$2"`, boot out with `bootout "system/${LABEL}" || true`. Then `wait_until_unloaded || die_not_unloaded "$3"` and set `stopped=1`.
  - Step headings in `common.sh` use one shared wording without `sudo`, because they also run in root-run scripts. This is a wording change and is listed in the PR. The four headings are:
    - `Stopping the watchdog (launchctl bootout, by plist path)`;
    - `It is still loaded; stopping it by label (system/${LABEL})`;
    - `Starting the watchdog (launchctl bootstrap system ${PLIST_DST})`;
    - `Waiting up to ${START_WAIT_SECONDS} s for the watchdog's start line in ${LOG_FILE}`.
  - `start_job_and_wait_for_start_line`: count the log lines, run `bootstrap system "${PLIST_DST}"` (on failure `return 1`; the caller prints its own text), then poll up to `START_WAIT_SECONDS` for ` start `. It sets `saw_start` and returns 0.
- Per-script contract (each including script defines these *before* the include; `common.sh` defines none): `die`, `step`, `fail_closed`, `REFUSAL`, `AGAIN`, `AS_ROOT`.
  - Source scripts define `fail_closed` on three lines (`fail_closed() {` / `  die "${1}"` / `}`, so `function_text` finds it), and `AGAIN="run this again"`. Every template's `fail_closed` uses the same three-or-more-line shape.
  - Behaviour change, listed in the PR A description: `changing=0` moves from right after the bootstrap to right after `start_job_and_wait_for_start_line` returns, which is after the start-line wait. So an interrupt during that wait now triggers `on_exit`'s report, which is harmless and more accurate.
  - `install.sh` uses `REFUSAL="refusing to install"`; `uninstall.sh` uses `"nothing was stopped or removed"`.
- `common.sh` has no `printf`/`echo` code. Every root command in it starts with `${AS_ROOT:+"$AS_ROOT"} `. Paths appear only through the constants: there are no `/Library`, `/usr/local` or `/var` literals inside function bodies.
- `scripts/install.sh` and `scripts/uninstall.sh` source it once, after the EUID/tty guards and the repo-dir resolution, via the two lines `# shellcheck source=pkg/lib/common.sh` and `source "${REPO_DIR}/pkg/lib/common.sh"`. `uninstall.sh` gains the same `REPO_DIR` resolution as `install.sh`. Both keep `readonly AS_ROOT="/usr/bin/sudo"`. `install.sh` keeps `on_exit`, the build, the summary and the final `--check`. Calls:
  - `install.sh`: `stop_job "The installed watchdog was not stopped and no files were replaced." "The installed watchdog may have been stopped just now; no files were replaced." "no files were replaced"`, on the line right after `changing=1`, after `plan_removal "${PLIST_DST}"`.
  - `install.sh`: `start_job_and_wait_for_start_line || die "<today's bootstrap text>"`.
  - `uninstall.sh`: `stop_job "Nothing was changed." "The watchdog may have been stopped just now; no files were removed." "no files were removed"`, followed on the next line by `if [ "${stopped}" -eq 1 ]; then removed=1; fi`.
- `tests/support/mod.rs` gets the helpers moved from `tests/scripts.rs`: `repo_path`, `read`, `code_of`, `code_lines_with`, `lines_with`, `only_line`, `constant`, `function_body`, `function_text`, `ShellRun`, and `assert_not_root()`.
  - `shellcheck(files: &[&str])` honours `FSW_REQUIRE_SHELLCHECK`.
  - `run_functions(spec: &Harness, tail: &str) -> ShellRun` is the generalised harness. `Harness { defs_from: &str /* file supplying die/step/fail_closed/REFUSAL/AGAIN */, functions: &[&str], from: &str /* file supplying the functions */, prelude: &str /* constants, AS_ROOT, fake statuses */ }`.
  - Fakes, each substituted for its absolute path:
    - `fake_launchctl`: a status queue for `print` only, where the last status repeats; `bootout` returns 0, and `bootstrap` returns 0 unless `BOOTSTRAP_STATUS` is set. It records argv to stderr as `launchctl <args>`.
    - `fake_sleep`; `fake_stat`/`fake_ls` (as today, plus `OddDir`).
    - `fake_rm`: records `rm <args>`, then removes only paths under the test's scratch dir, using the real `/bin/rm` inside the harness prelude (which is not copied code, so S4's guard does not apply to it). Any other path → `exit 97`. So a removal really happens, and a later `path_exists` "still there" re-check behaves as in production.
    - `fake_mv`, `fake_install`, `fake_awk`, `fake_pkgutil`.
    - `fake_env`: the whole literal `/usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin` is replaced by `fake_env` **before** the S4 guard runs. That literal has an unquoted `/` (`PATH=…`), and this one substitution is the only exception to the guard. `fake_env` records its argv and exits with `CHECK_STATUS`.
    - `${AS_ROOT:+"$AS_ROOT"}` stays as it is. The prelude sets `AS_ROOT=""`, or `AS_ROOT=fake_sudo` (which records and runs `"$@"`) for the source form.
  - The S4 guard is kept. `run_job_functions`/`run_dir_functions` become thin wrappers that take `die` from the script under test and the functions from `common.sh`.

- [ ] **Step 1: Failing tests** (in `tests/scripts.rs`):
  - `source_scripts_source_common_and_define_none_of_its_functions`: each source script has exactly one code line `source "${REPO_DIR}/pkg/lib/common.sh"`, preceded by the shellcheck directive. `die() {`, `step() {`, `fail_closed() {`, `readonly REFUSAL=`, `readonly AGAIN=` and `readonly AS_ROOT="/usr/bin/sudo"` all come before it. None of `COMMON_FUNCTIONS` (the 13 names above; A3 adds `remove_old_location`, A4 adds `forget_receipt`) has a `name() {` line in the script.
  - `common_shellcheck_directives_are_pinned`: for each `name() {` in `common.sh`, the line above is exactly the SC2329 directive **iff** no other `common.sh` function body calls `name`. Every line inside a function body matching `^\s*(stopped|saw_start|old_removed)=` is directly preceded by `# shellcheck disable=SC2034`.
  - `common_defines_no_die_step_or_refusal`: no `die() {`, `step() {`, `fail_closed() {`, and no `REFUSAL=`, `AGAIN=` or `AS_ROOT=` in `common.sh`. No `printf`/`echo` in its code.
  - `common_root_commands_use_as_root` (token check on the raw lines of `common.sh`, comments excluded): for each command token `/bin/launchctl bootout`, `/bin/launchctl bootstrap`, `/bin/rm`, `/bin/mv`, `/usr/bin/install` and `/usr/sbin/pkgutil --forget`, the number of occurrences equals the number of occurrences of `${AS_ROOT:+"$AS_ROOT"} ` immediately followed by that token. So every such command is immediately preceded by the prefix, wherever it sits in the line. This is satisfiable by the pinned forms `if ! ${AS_ROOT:+"$AS_ROOT"} /bin/launchctl bootstrap system "${PLIST_DST}"; then` (A2) and `out="$(${AS_ROOT:+"$AS_ROOT"} /usr/sbin/pkgutil --forget "${PKG_ID}" 2>&1)"` (A4); both lines are pinned verbatim by this test. `/usr/sbin/pkgutil --pkg-info` is the one explicit exception, and it must **not** carry `AS_ROOT`: it only reads the receipt database, and running it without root lets a source uninstall with nothing installed finish without a password prompt (A4). No `sudo` appears in `common.sh`'s code.
  - `stop_job_boots_out_by_path_only_when_plist_planned`: `wait_until_unloaded` queries once more. So with the plist planned and `print` statuses `[0, 113]`, the calls are `print`, `bootout system <plist>`, `print`, `print`. With it not planned and statuses `[0, 0, 113]`, they are `print`, `print`, `bootout system/test.label`, `print`.
  - **Existing tests: explicit mapping.** Every test in `tests/scripts.rs` keeps every assertion. Where a literal moved into `common.sh`, the replacement assertion is given below. "Unchanged" means the test is untouched apart from importing helpers from `support`.

| Test | A2 change (A3/A5 changes in those tasks) |
|---|---|
| `code_of_keeps_commands_and_drops_quoted_text` | Unchanged (`code_of` moves to `support`). |
| `scripts_parse` | Also `bash -n pkg/lib/common.sh`. |
| `scripts_are_executable_bash` | Unchanged for the two scripts. New assertion: `common.sh` is mode 0644 and its line 1 is `# shellcheck shell=bash`. |
| `scripts_pass_shellcheck` | Runs with `-x` from the repo root, through `support::shellcheck`, which honours `FSW_REQUIRE_SHELLCHECK`. The file list adds `pkg/lib/common.sh` itself, checked directly. |
| `scripts_are_strict_and_use_absolute_tools` | Also scans `common.sh`, without the strict-first rule. Allows exactly the one `source "${REPO_DIR}/pkg/lib/common.sh"` line per script. Strips the literal `${AS_ROOT:+}` before the no-unquoted-`$` check. |
| `plist_lints`, `plist_has_only_the_expected_keys` | Unchanged. |
| `plist_values` | Unchanged in A2; path changes in A3. |
| `paths_match_production` | `constant()` reads `LABEL`, `BIN_DST`, `BIN_TMP`, `PLIST_DST`, `PLIST_TMP`, `LOG_FILE`, `BIN_DIR`, `PLIST_DIR` and `LOCK_DIR` from `common.sh`. The `launchctl`-by-absolute-path check scans `common.sh`. |
| `install_sudo_only_after_build` | The sudo-line assertions are kept on `install.sh`. Added: every `stop_job`, `start_job_and_wait_for_start_line` and `plan_removal` call line comes after both the build line and `/usr/bin/sudo -v`. |
| `install_forgets_a_saved_sudo_password_before_the_build`, `install_never_installs_a_stale_build`, `install_final_error_names_the_actual_cause` | Unchanged (their lines stay in `install.sh`). |
| `install_refuses_symlinked_sources` | `function_body(require_plain_file)` is read from `common.sh`. The call-site assertions stay on `install.sh`. **A5:** "the two files root reads from the repository" becomes three (`BUILT`, `PLIST_SRC`, `HELPER_BUILT`). Each has exactly two `require_plain_file` lines: one before `first_root_sudo`, and one immediately before its root `install` line. |
| `install_marks_the_change_before_stopping_the_old_job` | The bootout lines are now asserted inside `function_body(common, "stop_job")`: by-path line < by-label line < `wait_until_unloaded \|\| die_not_unloaded "${3}"`. In `install.sh`, the `stop_job "…"` call is the line right after `changing=1`, and `changing=0` is the line right after `start_job_and_wait_for_start_line \|\| die "launchctl bootstrap failed…"`. The `on_exit` body assertions are unchanged. |
| `install_has_euid_and_tty_guards` | The limit becomes min(first sudo line, the `source` line), so both guards come before `common.sh` is loaded. The rest is unchanged. |
| `install_refuses_directories_others_can_write` | The 7 check needles and the `[0-7][0-7][0-7]` assertion are read from `common.sh`. The loop, `USR_LOCAL` and `BIN_DIR` assertions stay on `install.sh` (A3 rewrites them). The effect list gains `stop_job "`, `start_job_and_wait_for_start_line` and (A3) `remove_old_location`. It also scans `common.sh`'s `${AS_ROOT:+"$AS_ROOT"}` lines, which are function bodies and so need no order check, but none of those functions may be *called* before `last_check`. Every effect call line in `install.sh` must come after the last `require_root_only_dir "${BIN_DIR}"`. |
| `install_refuses_odd_destinations` | `only_line(common, "require_file_or_absent() {")`. The `install.sh` call lines are unchanged. |
| `install_stops_the_old_job_by_plist_path` | Literal replaced. In `stop_job`'s body, `if planned "${PLIST_DST}"; then` is immediately followed by `${AS_ROOT:+"$AS_ROOT"} /bin/launchctl bootout system "${PLIST_DST}" \|\| true`. Then come `${AS_ROOT:+"$AS_ROOT"} /bin/launchctl bootout "system/${LABEL}" \|\| true` and the wait, in that order. In `install.sh`: `plan_removal "${PLIST_DST}"` < `stop_job` call < `"${BUILT}" "${BIN_TMP}"`. |
| `install_binary_goes_to_temp_name_then_mv` | The temp/mv assertions are unchanged. `plist_rename < bootstrap` becomes `plist_rename <` the `start_job_and_wait_for_start_line` call line. The `/usr/bin/install` and `/bin/mv` line counts are kept (A3 and A5 update the counts: A3 replaces the two `-m 0755` folder lines with one `-m 1755`; A5 adds one install and one mv). |
| `install_says_plainly_when_the_watchdog_is_not_running` | The bootstrap literal moves. Now: `common.sh` has exactly one `if ! ${AS_ROOT:+"$AS_ROOT"} /bin/launchctl bootstrap system "${PLIST_DST}"; then` followed by `return 1`. In `install.sh`, the call line is `start_job_and_wait_for_start_line \|\| die "launchctl bootstrap failed. …"` (today's text). The `on_exit` assertions are unchanged. |
| `install_runs_check_by_full_path_and_fails_with_it` | The bootstrap and `index($0, " start ")` lines are asserted in order inside `start_job_and_wait_for_start_line`. `readonly START_WAIT_SECONDS=10` is read from `common.sh`. In `install.sh`: start call < `if /usr/bin/sudo "${BIN_DST}" --check; then`. The summary and exit assertions are unchanged. **A5:** the summary needle `Uninstall:    %s/scripts/uninstall.sh` becomes the exact new line `printf 'Uninstall:    sudo %s   (or %s/scripts/uninstall.sh)\n' "${HELPER_DST}" "${REPO_DIR}"`. |
| `install_echoes_each_step` | Kept for `install.sh`'s own `/usr/bin/sudo` lines. Added: each `${AS_ROOT:+"$AS_ROOT"}` line in `common.sh` has a `step "` line earlier in the same function body. There are no exemptions: `remove_old_location` (A3) prints its step *before* the rm, and `forget_receipt` (A4) prints its step before `pkgutil --forget` and returns silently, *before* any root command, when there is no receipt. |
| `uninstall_removes_binary_and_plist_and_keeps_log` | `by_path` is asserted in `stop_job` (as above). In `uninstall.sh`: `stop_job` call < `for path in …` < `/usr/bin/sudo /bin/rm -f "${path}"`. The `path_exists` definition is in `common.sh`. `if path_exists "${path}"; then` appears once in `plan_removal` (in `common.sh`) and once in `uninstall.sh` (the verify after rm), with the `die "${path} is still there"` line right after it. `if job_loaded_or_die "` is in `stop_job`. The rm and log assertions are unchanged. |
| `uninstall_never_touches_the_lock` | `readonly LOCK_DIR=…` is now in `common.sh`. In `uninstall.sh`, the `LOCK_DIR` uses are exactly the `path_exists` line and the `printf 'Kept the lock folder…'` line. The no-`/var/run` scan covers `uninstall.sh` and `common.sh`, skipping only the `LOCK_DIR` constant line. The rest is unchanged. |
| `uninstall_checks_every_folder_above_a_file_from_the_root_down`, `uninstall_refuses_each_kind_of_folder_others_could_change`, `uninstall_plans_only_files_that_exist_under_checked_folders` | `run_dir_functions` takes `die` and `REFUSAL` from `uninstall.sh` and `path_exists`, `require_root_only_dir`, `require_root_only_parents`, `plan_removal` and `planned` from `common.sh`. Outputs are identical. |
| `uninstall_and_install_use_the_same_folder_check` | Becomes: `require_root_only_dir() {` appears once in `common.sh` and in neither script. `constant(install, "REFUSAL")` is still `refusing to install`. The 7-`die`/`; ${REFUSAL}"` counts are read from `common.sh`. |
| `uninstall_checks_folders_before_it_stops_or_removes_anything` | The plan line, `removed=0` and the removal loop stay in `uninstall.sh`. `plan < removed=0 <` the `stop_job` call (which replaces `main_flow_questions[0]`). The line right after the `stop_job` call is exactly `if [ "${stopped}" -eq 1 ]; then removed=1; fi` (it replaces today's `removed=1` inside the stop block). The sudo lines in `uninstall.sh` come after the plan. `plan_removal`'s body and the `planned_files="` count (2) are read from `common.sh`. |
| `readme_covers_the_required_items` | Unchanged in A2 (A3, A5 and C4 update it). |
| `job_query_has_three_answers`, `main_flow_stops_when_launchd_gives_no_clear_answer`, `waiting_for_the_job_to_go_never_takes_a_failure_for_gone`, `a_wait_that_gave_up_says_which_way_and_stops` | `run_job_functions(script, …)` takes `die` and `fail_closed` from `script` and the job functions from `common.sh`. Expected outputs are byte-identical, because the source `fail_closed` forwards to `die`. |
| `only_one_place_asks_launchd_and_only_one_decides` | Applied once to `common.sh`: one `launchctl print` line, the exact `loaded`/`absent`/`unknown` case lines, and `query_job` called only by `job_loaded_or_die` and `wait_until_unloaded`. In `install.sh`, `query_job` is called once, in `on_exit`. In `uninstall.sh` it is never called. The `job_state` readers are the same functions plus `die_not_unloaded` and `on_exit`. |
| `install_main_flow_asks_through_the_fail_closed_helper`, `uninstall_main_flow_asks_through_the_fail_closed_helper` | The two `if job_loaded_or_die` lines are asserted in `stop_job` as `if job_loaded_or_die "${1}"; then` and `  if job_loaded_or_die "${2}"; then`, with the bootouts between and after (as above). The call lines in the scripts are the exact `stop_job "…" "…" "…"` strings given in Interfaces. `install.sh`: the call is the line right after `changing=1`. `uninstall.sh`: the call is the first non-blank line after `removed=0`. In each script the call comes before the first root command. |
| `install_exit_handler_never_guesses_and_never_dies` | `on_exit` stays in `install.sh`. `run_job_functions(INSTALL, &["on_exit"], …)` reads the `extra` functions from the script under test and the job functions from `common.sh`. Expected text is unchanged. |
| `the_job_function_harness_refuses_real_commands` | Kept. Added refusal cases: `  ${AS_ROOT:+"$AS_ROOT"} /bin/rm -f x` (refused unless `/bin/rm` was substituted), and `/usr/bin/env PATH=/x y` (refused: only the exact `env -i` literal is substituted). |
- [ ] **Step 2:** `cargo test --test scripts` → the new tests FAIL; re-pointed ones FAIL (no `common.sh`).
- [ ] **Step 3:** Create `common.sh`, move the code, add `stop_job`/`start_job_and_wait_for_start_line`, and wire up both scripts.
- [ ] **Step 4:** `cargo test` and `FSW_REQUIRE_SHELLCHECK=1 cargo test --test scripts` → PASS. Walk the mapping table row by row against the diff of `tests/scripts.rs`: each pre-existing `assert` either is still present or is replaced exactly as its row says. Copy the table into the PR description, with the step-heading wording changes added.
- [ ] **Step 5:** Commit `refactor: move root-side script logic into pkg/lib/common.sh (oxk.82)`.

### Task A3: Binary location move and old-location cleanup (DC7)

**PR:** A. **Depends on:** A2. **Safety:** S1–S6.
**Files:** Modify `pkg/lib/common.sh`, `scripts/install.sh`, `scripts/uninstall.sh`, `launchd/local.fseventsd-watchdog.plist`, `tests/scripts.rs`, and `README.md`. Stale comments get fixed too:
- the `/usr/local/libexec` lines in `scripts/install.sh`'s header (~line 14) and near the folder creation (~line 263);
- `scripts/uninstall.sh`'s "These must match src/config.rs and scripts/install.sh" comment, which becomes "pkg/lib/common.sh holds the paths". README path edits only; the full rewrite is Task C4:
- `/usr/local/libexec` → the new path in "What gets installed" and in every `--check` command, including the old path at ~line 215;
- the paragraph at ~line 96 ("If `/usr/local` or `/usr/local/libexec` does not exist yet, the installer creates it") becomes "If `/Library/PrivilegedHelperTools` does not exist yet, the installer creates it (root:wheel, mode 1755)";
- one line saying an old `/usr/local/libexec` copy is removed on upgrade.

**Interfaces — Produces:**
- `common.sh` constants:
  - `BIN_DIR="/Library/PrivilegedHelperTools"`, `BIN_DST`, `BIN_TMP`.
  - `OLD_BIN_DST="/usr/local/libexec/fseventsd-watchdog"`, `OLD_BIN_TMP="/usr/local/libexec/.fseventsd-watchdog.new"`.
- `remove_old_location`: for each of `OLD_BIN_DST`, `OLD_BIN_TMP`:
  - absent → nothing.
  - a symlink or not a regular file → `step "left ${path} in place: it is not a plain file; it is not running, so delete it yourself if you want it gone"`.
  - else, if `( require_root_only_parents "${path}" ) >/dev/null 2>&1` → `step "removing the old copy ${path}"`, then `${AS_ROOT:+"$AS_ROOT"} /bin/rm -f "${path}"`. The step comes first, per the `install_echoes_each_step` rule.
  - otherwise → `step "left ${path} in place: a folder above it can be changed by users other than root; it is not running, so delete it yourself if you want it gone"`.
  - It always returns 0, never removes folders, and a comment notes that every failure in the check path is an explicit `die`/`exit`, so the subshell is safe in an `if` context.
- `install.sh`:
  - The pre-sudo folder loop is exactly `for dir in "/" "/Library" "${PLIST_DIR}"; do`, plus `require_root_only_dir "${BIN_DIR}"` if present. `/usr` and `USR_LOCAL` are removed.
  - After `sudo -v`: if `${BIN_DIR}` is missing, `/usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 1755 "${BIN_DIR}"`, then `require_root_only_dir "${BIN_DIR}"`.
  - The `rm -f` temp line also clears the stale `BIN_TMP`.
  - `remove_old_location` is called once, after the start sequence and before `--check`.
- `uninstall.sh` plans and removes only new-location files, `"${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}"` (`UNINSTALL_FILES`, the same four names as today with the new values). `OLD_BIN_DST`/`OLD_BIN_TMP` **never** go through `plan_removal` or the removal loop (decision 13 A). After `stop_job` and the removal loop's `done`, `uninstall.sh` calls `remove_old_location` once. An unsafe old copy is left with its message, and the uninstall finishes. If the old copy was removed, `remove_old_location` sets `old_removed=1`, and `uninstall.sh` sets `removed=1` from it, so the summary never says "Nothing to remove" after removing an old copy.
- `common.sh` gains the global `old_removed=0` (in the SC2034 group).
- Plist `ProgramArguments.0` becomes `/Library/PrivilegedHelperTools/fseventsd-watchdog`. The comment says "scripts/install.sh or the installer package copies this file".

- [ ] **Step 1: Failing tests** (`tests/scripts.rs`):
  - `plist_values`: `BINARY_PATH` = `/Library/PrivilegedHelperTools/fseventsd-watchdog`.
  - `paths_match_production`: `BIN_TMP` = `/Library/PrivilegedHelperTools/.fseventsd-watchdog.new`, plus `OLD_BIN_DST`/`OLD_BIN_TMP` as above, and `BIN_DST` equals plist `ProgramArguments.0`.
  - `install_refuses_directories_others_can_write` is rewritten for the move. The check needles (read from `common.sh`) are kept. The loop line is exactly `for dir in "/" "/Library" "${PLIST_DIR}"; do`, and `/usr` and `USR_LOCAL` are absent from `install.sh`; this replaces the `USR_LOCAL` constant, the two `USR_LOCAL` checks and the `/usr/local` creation assertions. The `BIN_DIR` assertions are kept with new literals:
    - the pre-sudo check is preceded by `if [ -e "${BIN_DIR}" ] || [ -L "${BIN_DIR}" ]; then`;
    - `/usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 1755 "${BIN_DIR}"` replaces the `-m 0755` line, comes 2 lines after `if [ ! -e "${BIN_DIR}" ]; then`, and follows `first_sudo` and the loop;
    - the unconditional `require_root_only_dir "${BIN_DIR}"` after it is `last_check`.
    The effect list (A2) gains `remove_old_location`; all effect calls come after `last_check`.
  - `install_binary_goes_to_temp_name_then_mv`: the `/usr/bin/install ` line count drops by one (the two folder-creation lines become one).
  - `CHECK_BINARY` uses `/Library/PrivilegedHelperTools/fseventsd-watchdog`, and the expected fake-stat call list becomes `/`, `/Library`, `/Library/PrivilegedHelperTools`.
  - `remove_old_location_removes_only_plain_files_under_root_only_folders`: harness with scratch `OLD_*` paths. Plain file + fake stat all-root → the message `removing the old copy …` is printed before the fake rm is called with that path. Absent → no calls, no output.
  - `remove_old_location_leaves_unsafe_old_copy` (Review Focus 1): parent `OddDir{stat: "501 755 Directory"}`, `"0 775 Directory"`, an ACL `allow`; a symlink; a directory. Each → exit 0, no fake rm call, the exact `left … in place: …` message.
  - `stale_temps_are_cleared_in_both_locations` (Review Focus 5): `OLD_BIN_TMP` present → removed by `remove_old_location`. The `install.sh` temp `rm -f` line includes `"${BIN_TMP}"`.
  - `install_removes_old_location_after_start`: one call, after the `start_job_and_wait_for_start_line` line and before `--check`.
  - `UNINSTALL_FILES` keeps its four names (now resolving to the new location); `uninstall_removes_binary_and_plist_and_keeps_log` is unchanged apart from the A2 mapping.
  - `uninstall_never_plans_the_old_location`: no `plan_removal` line and no `for path in` line in `uninstall.sh` (or, from A4, in the helper template) mentions `OLD_BIN_DST` or `OLD_BIN_TMP`.
  - `uninstall_sh_calls_remove_old_location_after_stop_job`: exactly one `remove_old_location` line in `uninstall.sh`, after the `stop_job` call line and after the removal loop's `done`. It is followed by `if [ "${old_removed}" -eq 1 ]; then removed=1; fi`.
  - `remove_old_location_sets_old_removed`: harness: plain old copy under root-only folders → `old_removed` is 1. Unsafe or absent → it stays 0.
  - `scripts_mention_no_old_install_path`: outside `common.sh`'s `OLD_BIN_*` constants, no line in `install.sh` or `uninstall.sh` (comments included) contains `/usr/local/libexec`.
  - `readme_covers_the_required_items` uses the new `BINARY_PATH`. New needles: `/Library/PrivilegedHelperTools` and `mode 1755`. It also asserts that README no longer contains `/usr/local/libexec/fseventsd-watchdog --check` or `If \`/usr/local\``.
- [ ] **Step 2:** `cargo test --test scripts` → FAIL.
- [ ] **Step 3:** Implement; update the plist and README paths.
- [ ] **Step 4:** `cargo test` and `plutil -lint` (in `plist_lints`) → PASS.
- [ ] **Step 5:** Commit `feat: install to /Library/PrivilegedHelperTools and clean up the old location`.

### Task A4: `scripts/assemble.sh` and the uninstall helper (§2, §4)

**PR:** A. **Depends on:** A3. **Safety:** S1–S6 (tests run `assemble.sh` only, as non-root, into scratch dirs; never the assembled helper).
**Files:** Create `scripts/assemble.sh`, `pkg/uninstall-helper.sh`, `tests/pkg_scripts.rs`. Modify `pkg/lib/common.sh`.

**Interfaces — Produces:**
- `scripts/assemble.sh TEMPLATE OUTPUT LAST_LINE` (`#!/bin/bash`, strict, absolute tools, mode 0755). It requires the template to contain the marker pair exactly once: `# shellcheck source=pkg/lib/common.sh` followed by `source "${COMMON_SH:?only scripts/assemble.sh can build this file}"`. It replaces the pair with `common.sh` minus its first line, then appends `LAST_LINE`. It writes `OUTPUT.tmp`, refuses if any code line of the result is `source …` or `. …`, `chmod 0755`, and `mv`s it into place. It exits 1 with a message for a wrong marker count or a missing template. It never runs as root (it refuses if `EUID` is 0).
- `common.sh` additions:
  - Constants `HELPER_DST="/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall"`, `HELPER_TMP="/Library/PrivilegedHelperTools/.fseventsd-watchdog-uninstall.new"` and `PKG_ID="io.github.dsifry.fseventsd-watchdog"`. `paths_match_production` pins all three.
  - `forget_receipt`:
    - First `/usr/sbin/pkgutil --pkg-info "${PKG_ID}" >/dev/null 2>&1`, deliberately **without** `AS_ROOT`; this is the exemption named in A2's `common_root_commands_use_as_root`. If there is no receipt, return 0 silently. So a source uninstall with nothing installed never asks for a password.
    - Otherwise `step "forgetting the installer receipt ${PKG_ID}"`, then `out="$(${AS_ROOT:+"$AS_ROOT"} /usr/sbin/pkgutil --forget "${PKG_ID}" 2>&1)"` (exactly this form, so A2's token check holds), captured inside an `if`/`||` so `set -e` does not stop on a non-zero exit.
    - Output containing `No receipt for` (a race) → silent. Any other failure → `step "could not forget the installer receipt ${PKG_ID} (<output>); this is harmless, and pkgutil --forget ${PKG_ID} retries it"`.
    - It always returns 0.
- `pkg/uninstall-helper.sh` (template, `#!/bin/bash -p` + prologue, mode 0755):
  - `die`/`step` print `fseventsd-watchdog: %s`. `fail_closed` prints `fseventsd-watchdog: could not tell whether the running watchdog stopped; restart the Mac and ${AGAIN}.` and exits 1.
  - `readonly AS_ROOT=""`, `readonly REFUSAL="nothing was stopped or removed; see https://dsifry.github.io/fseventsd-watchdog/#uninstall for what to do"`, and `AGAIN="run it again"`, then the marker. `AGAIN` is deliberately **not** readonly in the helper, because `choose_mode` reassigns it for package mode; in all other scripts it is readonly. It has no last line; `assemble.sh` adds it.
  - `choose_mode "$@"`: no args → `mode=terminal`. Exactly `--package <volume>` → `mode=package volume=<volume>` and `AGAIN="open the uninstaller again"`. Anything else → `printf 'fseventsd-watchdog: unknown option %s; run it with no options.\n' "${1}" >&2; exit 2`.
  - `require_euid_0`: if `EUID` is not 0, `die "run this with sudo, for example \`sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall\`."`.
  - `uninstall_everything`:
    - `plan_removal` over `"${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}" "${HELPER_DST}"`. The old location is never planned (decision 13 A).
    - `stop_job "Nothing was changed." "The watchdog may have been stopped just now; no files were removed." "no files were removed"`.
    - Remove planned files in that order, `HELPER_DST` last, each followed by a `path_exists` re-check with its own next step: `die "${path} is still there after removing it; restart the Mac and ${AGAIN}, or see https://dsifry.github.io/fseventsd-watchdog/#uninstall"`. In tests, `fake_rm` really removes scratch paths, so the re-check passes. A comment says unlinking the running script is safe because bash keeps its open file.
    - `remove_old_location` (after the removal loop, before `forget_receipt`; its own `removing the old copy …` / `left … in place …` lines are part of the output).
    - `forget_receipt`.
    - Summary lines (prefixed): `stopped the running watchdog` if `stopped` is 1; `removed <path>` per file; `nothing to remove: fseventsd-watchdog is not installed` only if `stopped` is 0, no planned file was removed **and** `old_removed` is 0; `kept the log <LOG_FILE>: delete it yourself if you no longer want it`; `kept the lock folder <LOCK_DIR>: macOS clears it at the next restart, and it does not get in the way of installing again`.
  - `main`: `choose_mode "$@"` → `require_euid_0` → if `mode=package` and `"${volume}" != "/"`, `die "this package removes fseventsd-watchdog only from the startup disk; open it again and choose the startup disk."` → `uninstall_everything`.
  - Assembled forms: installed helper = template + `main "$@"`; uninstall package `postinstall` = template + `main --package "$3"`.

- [ ] **Step 1: Failing tests** (`tests/pkg_scripts.rs`; every test that runs anything calls `support::assert_not_root()` first):
  - `assemble_inlines_common_verbatim_and_appends_last_line`: output == template with the marker pair replaced by `common.sh` minus line 1, plus `main "$@"\n`. Mode 0755. No `source`/`.` code line.
  - `assemble_refuses_template_without_exactly_one_marker`: 0 and 2 markers → non-zero exit, no output file.
  - `assemble_is_strict_and_uses_absolute_tools` (same rules as `scripts_are_strict_and_use_absolute_tools`; starts `#!/bin/bash`, mode 0755, has the EUID-0 refusal) and `assemble_passes_shellcheck`.
  - `helper_forms_differ_only_in_last_line`: the two assembled forms are equal except their last lines `main "$@"` / `main --package "$3"`.
  - `root_run_files_start_with_the_prologue`: the template's and both assembled forms' first six **raw** lines (not `code_of` lines, which would skip the `#!` shebang as a comment) equal the Global Constraints prologue.
  - `helper_chooses_mode_only_from_arguments`: harness runs `choose_mode` then `echo "${mode} ${volume:-}"`.
    - `()` → `terminal`. `(--package /)` → `package /`.
    - `(--package)`, `(--help)`, `(-x)`, `(--package / extra)` and `(terminal)` → exit 2, stderr exactly `fseventsd-watchdog: unknown option <first arg>; run it with no options.\n`.
    - Static: no `$0`, `BASH_SOURCE`, `dirname` or `INSTALLER_` in the template.
  - `helper_refuses_without_root`: harness runs `require_euid_0` → exit 1, exact sudo sentence.
  - `helper_volume_refusal_is_pinned` (static): `main`'s body contains exactly `    die "this package removes fseventsd-watchdog only from the startup disk; open it again and choose the startup disk."`.
  - `helper_refusal_names_a_next_step`: harness `plan_removal` with an `OddDir` owner 501 above a present scratch file → exit 1, and stderr ends with `; nothing was stopped or removed; see https://dsifry.github.io/fseventsd-watchdog/#uninstall for what to do\n`.
  - `helper_package_mode_checks_the_volume_before_any_change` (static, S4): in `main`'s body, the `"${volume}" != "/"` line comes before the `uninstall_everything` call. Top-level code is only function definitions, globals, constants and the final `main` line. `uninstall_everything` is the only caller of `stop_job`/`forget_receipt`/rm.
  - `helper_removes_itself_last_keeps_log_and_lock`: `HELPER_DST` is last in the plan list and in the removal order. No rm line mentions `LOG_FILE`/`LOCK_DIR`. `forget_receipt` comes after the removal loop.
  - `helper_never_runs_installed_files`: no code line whose command word is `"${HELPER_DST}"`, `"${BIN_DST}"` or `/Library/…`.
  - `forget_receipt_ignores_no_receipt` (Review Focus 2):
    - Fake `pkgutil --pkg-info` exits 1 → return 0, no output, and no `--forget` call. With `AS_ROOT=fake_sudo`, no sudo call either.
    - `--pkg-info` 0 and `--forget` prints the observed `No receipt …` line with exit 1 → return 0, and only the `forgetting …` step is printed.
    - `--forget` exits 0 → return 0.
    - `--forget` prints `pkgutil: permission denied` with exit 1 → return 0 and the exact `could not forget …` line.
  - `uninstall_with_nothing_installed_succeeds` (Review Focus 3): harness runs `uninstall_everything`, all scratch paths absent, fake launchctl `[113]`, `pkgutil --pkg-info` exit 1 → exit 0, output contains `nothing to remove: fseventsd-watchdog is not installed`, no fake rm or pkgutil `--forget` calls.
  - `helper_calls_remove_old_location_after_stop_job` (static): in `uninstall_everything`, the order is `stop_job` < the removal loop < `remove_old_location` < `forget_receipt`.
  - `helper_summary_counts_old_copy_removal`: harness; only the scratch `OLD_BIN_DST` is present (plain, root-only parents); launchctl `[113]` → exit 0, output contains `removing the old copy`, and does not contain `nothing to remove`.
  - `uninstall_reports_a_stopped_job_even_with_no_files`: all paths absent, launchctl `[0, 113]` → exit 0, output contains `stopped the running watchdog`, and does not contain `nothing to remove`.
  - `helper_still_there_names_a_next_step`: a scratch file that `fake_rm` is told to leave in place → exit 1, stderr exactly `fseventsd-watchdog: <path> is still there after removing it; restart the Mac and run it again, or see https://dsifry.github.io/fseventsd-watchdog/#uninstall\n`.
  - `uninstall_everything_removes_planned_files_and_fails_closed`: all files present → the rm order matches the plan list, helper last. Fake launchctl `[5]` → exit 1, stderr exactly `fseventsd-watchdog: could not tell whether the running watchdog stopped; restart the Mac and run it again.\n`, no rm calls.
  - `root_run_files_pass_shellcheck`: template (`-x`) and both assembled forms.
  - `package_script_messages_name_a_next_step` (spec §2; extended in B1 to preinstall and postinstall). For each assembled package script:
    - every `die "…"` argument in the template and in the `common.sh` functions that script calls contains a next step: one of `https://dsifry.github.io/fseventsd-watchdog/`, ` again`, `run `, `open ` or `delete it yourself`. A message ending in `${REFUSAL}` or `${AGAIN}` counts when that variable's value itself has a next step;
    - `REFUSAL`, every `AGAIN` value and the `fail_closed` text each contain a next step;
    - `require_plain_file`, whose text has no next step, is never called (it is a source-route check that is inlined but unused).
- [ ] **Step 2:** `cargo test --test pkg_scripts` → FAIL.
- [ ] **Step 3:** Implement `assemble.sh`, the template and the `common.sh` additions.
- [ ] **Step 4:** `cargo test` and `FSW_REQUIRE_SHELLCHECK=1 cargo test --test pkg_scripts` → PASS.
- [ ] **Step 5:** Commit `feat: self-contained uninstall helper assembled from common.sh`.

### Task A5: Source route installs and removes the helper (D-G6)

**PR:** A. **Depends on:** A4. **Safety:** S1–S6.
**Files:** Modify `scripts/install.sh`, `scripts/uninstall.sh`, `tests/scripts.rs`, `README.md` (Uninstall section: add the `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall` route, and note that older source installs use `./scripts/uninstall.sh`).

**Interfaces — Produces:**
- `install.sh`:
  - Before the first root `sudo`, as the user: `/bin/mkdir -p "${REPO_DIR}/target/pkg"`, then `"${REPO_DIR}/scripts/assemble.sh" "${REPO_DIR}/pkg/uninstall-helper.sh" "${HELPER_BUILT}" 'main "$@"'`, where `readonly HELPER_BUILT="${REPO_DIR}/target/pkg/fseventsd-watchdog-uninstall"`.
  - `require_file_or_absent "${HELPER_DST}"` in the pre-checks.
  - `rm -f` of `BIN_TMP`, `PLIST_TMP` and `HELPER_TMP`.
  - `require_plain_file "${HELPER_BUILT}"` twice, as for the binary (spec §4): once right after assembling (before `first_root_sudo`), and once immediately before `/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0755 "${HELPER_BUILT}" "${HELPER_TMP}"` and `/usr/bin/sudo /bin/mv -f "${HELPER_TMP}" "${HELPER_DST}"`, after the binary and before the plist.
  - Summary line `Uninstall:    sudo ${HELPER_DST}   (or ${REPO_DIR}/scripts/uninstall.sh)`.
- `uninstall.sh` plans and removes `"${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}" "${HELPER_DST}"` (`UNINSTALL_FILES` gains the two helper names). The old location stays with `remove_old_location` (A3, decision 13 A), and `forget_receipt` comes after it. `forget_receipt` needs no password when there is no receipt.

- [ ] **Step 1: Failing tests:**
  - `install_assembles_and_installs_the_helper`: the `mkdir -p "${REPO_DIR}/target/pkg"` line comes immediately before the assemble line, and the assemble line comes before `first_root_sudo` and after the build. Exactly two `require_plain_file "${HELPER_BUILT}"` lines: the first after the assemble line and before `first_root_sudo`, the second immediately before the install line. Temp-then-`mv` order, as in `install_binary_goes_to_temp_name_then_mv`.
  - `install_refuses_odd_destinations` adds `HELPER_DST`. `install_binary_goes_to_temp_name_then_mv` raises the `/usr/bin/install ` count by one and the `/bin/mv ` count from 2 to 3. `install_refuses_directories_others_can_write`'s effect list adds `"${HELPER_BUILT}" "${HELPER_TMP}"`.
  - `uninstall_plans_only_new_location_files` (Review Focus 5): exact plan list `"${BIN_DST}" "${PLIST_DST}" "${BIN_TMP}" "${PLIST_TMP}" "${HELPER_TMP}" "${HELPER_DST}"`, `HELPER_DST` last, no `OLD_BIN_*` (the A3 test `uninstall_never_plans_the_old_location` still holds).
  - `uninstall_forgets_the_receipt_after_removing`: one `forget_receipt` line, after the `remove_old_location` line (which follows the loop's `done`).
  - `readme_covers_the_required_items` adds `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** `cargo test`, then the PR gate below → PASS.
- [ ] **Step 5:** Commit `feat: source install and uninstall handle the uninstall helper and receipt`.

### Task A6: PR A gate

- [ ] fmt, clippy, `cargo test`, coverage command, `FSW_REQUIRE_SHELLCHECK=1 cargo test` → all pass locally. A0's LICENSE and metadata are part of this PR.
- [ ] `/self-reflect` (CLAUDE.md Pre-PR Knowledge Capture); commit its approved output.
- [ ] Open PR A (refs #3). Its description lists every `tests/scripts.rs` assertion whose wording changed (A2). CI green on `macos-latest`. Close `oxk.82` on merge.
- [ ] Note to the user in the PR description: **do not reinstall from source after PR A merges, and do not install the H1 trial package** (verify it only). Keep the current old-path install (`/usr/local/libexec`) until H3, whose first step tests the signed package as an upgrade over it.

---

## PR B: package scripts, `build-pkg.sh`, `release.yml`, CI, toolchain, RELEASING.md (§3, §5, §6, §7)

### Task B1: Install package `preinstall` and `postinstall` (§3)

**PR:** B. **Depends on:** A4. **Safety:** S1–S6 (harness on functions only; never run as a whole script).
**Files:** Create `pkg/preinstall.sh`, `pkg/postinstall.sh`. Modify `tests/pkg_scripts.rs`.

**Interfaces — Produces** (both templates use the Global Constraints prologue, `die`/`step` prefixed, `AS_ROOT=""` and `AGAIN="open the installer again"`, the marker, and get the last line `main "$3"` from `assemble.sh`):
- `preinstall`:
  - `REFUSAL="it is not safe to install there; see https://dsifry.github.io/fseventsd-watchdog/#install-failed"`.
  - `fail_closed` prints exactly `fseventsd-watchdog: could not tell whether the running watchdog stopped; restart the Mac and open the installer again.` and exits 1.
  - `check_destinations`: `require_root_only_dir` on `"/" "/Library"`, on `"${BIN_DIR}"` if present, and on `"${PLIST_DIR}"`. `require_file_or_absent` on `BIN_DST`, `HELPER_DST`, `PLIST_DST`. Then `plan_removal "${PLIST_DST}"`.
  - `main <volume>`: if `"${1}" != "/"`, `die "this package installs only on the startup disk; open it again and install on the startup disk."`. Then `check_destinations`, then `stop_job` with the three source-uninstall-style phrases. `fail_closed` overrides their text.
- `postinstall`:
  - `readonly REFUSAL="the watchdog is installed and running, and this old file was left alone; see https://dsifry.github.io/fseventsd-watchdog/#install-failed"`. `remove_old_location`'s subshell check references `REFUSAL` (its output is discarded), and the next-step rule covers every script's `REFUSAL`.
  - `main <volume>`: `start_job_and_wait_for_start_line || die "macOS did not start the watchdog. If you turned it off in System Settings > General > Login Items & Extensions, turn it on and open this installer again."`.
  - If `saw_start` is 0: `step "warning: no start line appeared in ${LOG_FILE} within ${START_WAIT_SECONDS} s; it may only be slow, so check it in a minute as https://dsifry.github.io/fseventsd-watchdog/#check shows."`.
  - Run the check as `/usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin "${BIN_DST}" --check 2>&1 | /usr/bin/awk '{ print "fseventsd-watchdog: check: " $0 }'`. With `pipefail`, a failure leads to `step "warning: the health check did not say OK; the watchdog is installed and running, so see https://dsifry.github.io/fseventsd-watchdog/#check for what to do."`.
  - Then `remove_old_location`, then `exit 0`.

- [ ] **Step 1: Failing tests** (`tests/pkg_scripts.rs`; scripts are assembled into a scratch dir first):
  - `package_scripts_have_prologue_and_prefix`: prologue as in A4. `die`/`step`/`fail_closed` format strings start with `fseventsd-watchdog: `. There is no other `printf`/`echo` in `pkg/preinstall.sh`, `pkg/postinstall.sh` or `common.sh`. The helper template's one extra `printf` is `choose_mode`'s unknown-option line, which is pinned by A4's test. The awk prefix line is present.
  - `preinstall_rejects_other_volumes_before_any_launchctl_rm_or_pkgutil`, two parts:
    - Static: in assembled `preinstall`, top-level code is only definitions and `main "$3"`, and no `$1`/`$2` appears outside functions. In `main`'s body, the `"${1}" != "/"` line comes before the first `check_destinations`/`stop_job` line.
    - Harness: `main` with `/Volumes/Backup`, `""` and `//` → exit 1, stderr exactly `fseventsd-watchdog: this package installs only on the startup disk; open it again and install on the startup disk.\n`, zero fake stat/launchctl calls.
  - `preinstall_refuses_bad_folders_before_stopping`: for each of `/`, `/Library`, `BIN_DIR` and `PLIST_DIR` × {`501 755 Directory`, `0 775 Directory`, `0 757 Directory`, ACL `0: group:staff allow write`, `0 755 Symbolic Link`, stat fails} → exit 1, stderr ends with `; it is not safe to install there; see https://dsifry.github.io/fseventsd-watchdog/#install-failed\n`, zero launchctl calls. `BIN_DIR` absent → passes. A symlink or a directory at each destination → exit 1 with `remove it yourself and open the installer again`, zero launchctl calls.
  - `preinstall_fails_closed_on_unclear_launchd`: for each `UNCLEAR_STATUSES` value, and for `[0]` with `UNLOAD_WAIT_SECONDS=3` → exit 1 with the exact `fail_closed` sentence, no rm calls.
  - `postinstall_bootstrap_failure_is_an_error_with_login_items_sentence`: fake `launchctl bootstrap` exits 5 → exit 1, exact sentence, `remove_old_location` not reached (no fake stat calls on `OLD_*`).
  - `postinstall_check_failure_is_only_a_warning`: `fake_env` exits 1 → exit 0, the warning line, and `remove_old_location` ran. A fake awk log with no ` start ` → exit 0 and the start-line warning.
  - `postinstall_runs_check_with_clean_env_and_constant_path`: the exact `env -i` line (static). The harness tests run it through the `fake_env` substitution described in A2.
  - `root_run_files_use_constant_paths_only`: no `$0`, `BASH_SOURCE`, `dirname`, `${3}` or `$3` in any function body. The volume is only compared, never part of a path.
  - `package_scripts_pass_shellcheck` (templates with `-x`, assembled forms).
  - `package_script_messages_name_a_next_step` (from A4) now also covers assembled `preinstall` and `postinstall`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** PASS (with `FSW_REQUIRE_SHELLCHECK=1`).
- [ ] **Step 5:** Commit `feat: install package preinstall/postinstall scripts`.

### Task B2: Installer panes and Distribution templates (§3, §4)

**PR:** B. **Depends on:** none (parallel with B1). **Safety:** S1–S6.
**Files:** Create `pkg/distribution.xml`, `pkg/uninstall-distribution.xml`, `pkg/resources/welcome.html`, `pkg/resources/readme.html`, `pkg/resources/conclusion.html`, `pkg/uninstall-resources/welcome.html`, `pkg/uninstall-resources/conclusion.html`, `tests/pkg_build.rs` (static part).

**Interfaces — Produces:**
- Distribution templates with `@VERSION@`, `<title>fseventsd-watchdog @VERSION@</title>`, `<welcome file="welcome.html" mime-type="text/html"/>`, `<readme …/>`, `<conclusion …/>`, `<options customize="never" require-scripts="false" hostArchitectures="arm64,x86_64"/>`, `<volume-check><allowed-os-versions><os-version min="15.0"/></allowed-os-versions></volume-check>` (Apple allows `allowed-os-versions` only inside `volume-check`; this is the form `productbuild --synthesize` emits for a 15.0 minimum, with no `script` attribute), the `domains` element, and one choice with `pkg-ref id="io.github.dsifry.fseventsd-watchdog"`. A second `<pkg-ref id="io.github.dsifry.fseventsd-watchdog" version="@VERSION@">#component.pkg</pkg-ref>` carries the component file name that `build-pkg.sh` writes. The uninstall template carries `#uninstall-component.pkg`.
- The uninstall template has title `Uninstall fseventsd-watchdog`, welcome + conclusion only, and `pkg-ref` `….uninstall`.
- Pane wording is the builder's (spec "Left to the builder") but must carry every needle below.

- [ ] **Step 1: Failing tests** (static, `tests/pkg_build.rs`):
  - `install_welcome_pane_covers_spec`: the three installed paths, `runs as root`, `Background Items Added`, `upgrade`, `If Installer says the installation failed`, `Login Items & Extensions`, `Window > Installer Log`, `Show All Logs`, `fseventsd-watchdog:`, and the page URL.
  - `install_readme_pane_is_not_a_licence`: `Free software under the GNU GPL v3 or later`, `https://github.com/dsifry/fseventsd-watchdog`, page URL. No `<license` element in either template.
  - `install_conclusion_pane_covers_spec`: `Activity Monitor`, `All Processes`, `fseventsd-watchdog`, `Terminal`, `not shown`, `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check`, `OK`, `Uninstall-fseventsd-watchdog.pkg`, `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`, `#check`.
  - `uninstall_panes_cover_spec`: welcome has `Installer calls this an installation`, `Show All Logs`, `fseventsd-watchdog:`, `open the uninstaller again`, page URL. Conclusion has the log path, the lock folder path with the reason they are kept, `Login Items`, and `receipt` (the uninstall package's own receipt may remain; harmless, §4).
  - `distribution_templates_pin_os_arch_domains_panes_titles`: the `#component.pkg` / `#uninstall-component.pkg` pkg-ref lines; exact `domains` element, `min="15.0"`, `hostArchitectures="arm64,x86_64"`, `@VERSION@` exactly once in the install title, the expected pane elements per template.
  - Panes contain no `<script` and no `http://`.
  - `panes_have_no_placeholders`: no file under `pkg/resources/` or `pkg/uninstall-resources/` contains `PLACEHOLDER` (the panes never name the Team ID or the developer, so they need no C7 edit).
- [ ] **Step 2:** FAIL. **Step 3:** write the files. **Step 4:** PASS. **Step 5:** Commit `feat: Installer panes and Distribution templates`.

### Task B3: `scripts/build-pkg.sh` and package inspection tests (§5)

**PR:** B. **Depends on:** B1, B2. **Safety:** S1–S6. Tests build unsigned packages into `std::env::temp_dir()/fsw-pkg-<pid>-<name>` and inspect them; they never run `installer`.
**Files:** Create `scripts/build-pkg.sh`. Modify `tests/pkg_build.rs`, `.gitignore` (add the line `dist/`).

**Interfaces — Produces:** `scripts/build-pkg.sh VERSION BINARY [OUTDIR=dist] [INSTALLER_IDENTITY]` (`#!/bin/bash`, strict, absolute tools, refuses `EUID` 0).
- `VERSION` must match `^[0-9]+\.[0-9]+\.[0-9]+$`; `BINARY` must be a plain file (not a symlink).
- `/usr/bin/mktemp -d` work dir (removed by a `trap`). Staging root `chmod 0755`; `/usr/bin/install -d -m` for the three folders with the Global Constraints modes; `install -m 0755` the binary; the helper assembled straight into staging; `install -m 0644` the plist.
- Scripts dir: `preinstall`/`postinstall` assembled with `main "$3"`. Uninstall scripts dir: `postinstall` = helper + `main --package "$3"`.
- `readonly PKG_ID="io.github.dsifry.fseventsd-watchdog"` (it must equal `common.sh`'s value; tested).
- `/usr/bin/pkgbuild --root <staging> --ownership recommended --install-location / --identifier "${PKG_ID}" --version VERSION --scripts <dir> <tmp>/component.pkg`.
- `/usr/bin/pkgbuild --nopayload --scripts <uninstall-dir> --identifier "${PKG_ID}.uninstall" --version VERSION <tmp>/uninstall-component.pkg`.
- `/usr/bin/sed "s/@VERSION@/${version}/g"` into the Distribution files (global, since `@VERSION@` appears in the title and the pkg-ref).
- `/usr/bin/productbuild --distribution … --resources pkg/resources --package-path <tmp> [--sign "$IDENTITY" --timestamp] OUTDIR/fseventsd-watchdog.pkg`, and the same for `Uninstall-fseventsd-watchdog.pkg` with `pkg/uninstall-resources`.
- With an identity, `productbuild` output is captured, echoed, and the script exits 1 if it contains `unable to build chain to self-signed root`.
- It never calls `codesign`, `installer`, `sudo` or `launchctl`.

- [ ] **Step 1: Failing tests** (`tests/pkg_build.rs`, `#![cfg(target_os = "macos")]`; each calls `assert_not_root()`; binary = `env!("CARGO_BIN_EXE_fseventsd-watchdog")`, version `9.8.7`):
  - `install_package_payload_is_exact`: `pkgutil --expand` into `<x>`, then `lsbom -p fmug <x>/component.pkg/Bom`. The test first drops every entry whose last path component starts with `._`. Locally, files carry `com.apple.provenance`, which `xattr -cr` cannot remove, and `pkgbuild` writes it as AppleDouble `._<name>` entries (seen in the planner's scratch build). After that filter, the list equals exactly:
    ```
    .	40755	0	0
    ./Library	40755	0	0
    ./Library/LaunchDaemons	40755	0	0
    ./Library/LaunchDaemons/local.fseventsd-watchdog.plist	100644	0	0
    ./Library/PrivilegedHelperTools	41755	0	0
    ./Library/PrivilegedHelperTools/fseventsd-watchdog	100755	0	0
    ./Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall	100755	0	0
    ```
    If `--ownership recommended` yields a gid other than 0 for any entry, stop and report: the spec requires root:wheel and the plan does not change the build to make the test pass. The `._` filter exists only for local builds (in this test and in the Scripts listings below). The shipped packages must have **no** `._` entries anywhere, and the CI `package` job (B4) and the release `sign` job (B5) assert that **unfiltered**:
    - `lsbom -s <x>/component.pkg/Bom` lists no path component starting with `._`;
    - `find <x> <y> -name '._*'` prints nothing, which also covers the `Scripts/` folders;
    - for the uninstall package, `test ! -e <y>/uninstall-component.pkg/Bom && test ! -e <y>/uninstall-component.pkg/Payload`, because a `--nopayload` component has no Bom to run `lsbom` on. If either finds `._` entries on a runner, stop and report. Do not add the filter to CI or release, and do not strip entries by hand.
  - `payload_paths_match_common_constants`: `"." + BIN_DST`, `"." + HELPER_DST` and `"." + PLIST_DST` (read from `common.sh`) are payload paths. `build-pkg.sh`'s `readonly PKG_ID="…"` equals `common.sh`'s `PKG_ID`, and it is the identifier in `PackageInfo`.
  - Expanded layout: `pkgutil --expand` on a `productbuild` archive puts each component in a subfolder. So the paths are `<x>/component.pkg/{Bom,PackageInfo,Payload,Scripts/…}`, `<x>/Distribution`, `<y>/uninstall-component.pkg/{PackageInfo,Scripts/postinstall}` and `<y>/Distribution`. Every test and CI/release check uses these component-folder paths.
  - `packaged_scripts_are_present_executable_and_self_contained`: the file listings first drop every entry whose name starts with `._`; locally, AppleDouble files such as `Scripts/._preinstall` appear (see the BOM note above). Then:
    - `component.pkg/Scripts/` contains exactly `preinstall` and `postinstall`, both mode 0755, with no `source`/`.` lines, and each containing `common.sh` minus line 1 verbatim.
    - `uninstall-component.pkg/Scripts/postinstall` ends with `main --package "$3"` and otherwise equals the helper from `assemble.sh … 'main "$@"'`.
    - `uninstall-component.pkg/` (`--nopayload`) holds exactly `PackageInfo` and `Scripts/postinstall`: no `Payload`, no `Bom`.
  - `packaged_helper_equals_installed_form`: the payload helper bytes (`pkgutil --expand-full` into `<f>`, then `<f>/component.pkg/Payload/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`) equal `assemble.sh` output with `main "$@"`.
  - `distributions_in_built_packages`: the expanded `Distribution` of each package contains `fseventsd-watchdog 9.8.7` / `Uninstall fseventsd-watchdog`, `min="15.0"`, both architectures, the `domains` element, and no `<license`. `PackageInfo` has `version="9.8.7"` and the identifier.
  - `dist_is_the_ignored_default_output`: `.gitignore` has the line `dist/`; `build-pkg.sh` has exactly one line `out_dir="${3:-dist}"`.
  - `built_distributions_have_no_version_placeholder`: neither expanded `Distribution` contains `@VERSION@`.
  - `payload_files_are_the_inputs`: the payload plist bytes (from `pkgutil --expand-full`) equal `launchd/local.fseventsd-watchdog.plist`, and the payload binary bytes equal the input binary (`CARGO_BIN_EXE_fseventsd-watchdog`).
  - `build_pkg_rejects_bad_arguments`: version `1.2`, a missing binary and a symlink binary → non-zero, no `.pkg` in the output dir.
  - `build_pkg_is_strict_and_never_signs_the_binary_or_installs` (static): absolute tools; no code tokens `codesign`, `installer`, `sudo`, `launchctl`; the chain-warning `grep` line is present.
  - `build_pkg_passes_shellcheck`.
- [ ] **Step 2:** FAIL. **Step 3:** implement. **Step 4:** `cargo test --test pkg_build` → PASS. **Step 5:** Commit `feat: build-pkg.sh builds the install and uninstall packages`.

### Task B4: Toolchain pin, YAML dev-dependency, CI matrix and shellcheck enforcement (§7, §9)

**PR:** B. **Depends on:** B3. **Safety:** S1–S6.
**Files:** Create `rust-toolchain.toml`, `tests/workflows.rs`. Modify `tests/repo.rs` (created in A0), `.github/workflows/ci.yml`, `Cargo.toml` (+`Cargo.lock`).

**Interfaces — Produces:**
- `rust-toolchain.toml`: `[toolchain] channel = "1.100.1"`, `components = ["rustfmt", "clippy", "llvm-tools-preview"]`, `targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"]`, `profile = "minimal"`.
- `Cargo.toml`: `[dev-dependencies] yaml-rust2 = "0.13"`.
- `ci.yml`:
  - Top-level `permissions: contents: read`. Every `uses:` is pinned to a 40-hex SHA, with a trailing `# vX.Y.Z` comment, resolved at execution time with `gh api repos/<owner>/<repo>/commits/<tag> --jq .sha` (latest release tag).
  - Job `test`, matrix `os: [macos-latest, macos-15, macos-15-intel]`: checkout (`persist-credentials: false`), `rustup toolchain install` (reads `rust-toolchain.toml`; no `dtolnay/rust-toolchain`), `brew install shellcheck`, job env `FSW_REQUIRE_SHELLCHECK: "1"`, then fmt, clippy and `cargo test --locked`.
  - Job `coverage` (`macos-latest`): checkout (`persist-credentials: false`), `rustup toolchain install`, `taiki-e/install-action` for cargo-llvm-cov, then the existing coverage step unchanged.
  - Cost note: macOS minutes on a private repository are billed (at a multiple of Linux minutes), so the three-image matrix is cheaper once the repo is public. C5 and H2 can run early for that reason too.
  - Job `package` (`macos-latest`): build both targets `--release --locked`, `lipo -create` into `$RUNNER_TEMP/universal/fseventsd-watchdog`, assert `lipo -archs` is the set {arm64, x86_64}, then `scripts/build-pkg.sh <Cargo version> "$RUNNER_TEMP/universal/fseventsd-watchdog" "$RUNNER_TEMP/dist"` (no identity).
    - Then inspect the universal package: `pkgutil --expand-full` it to `<f>` and assert `lipo -archs <f>/component.pkg/Payload/Library/PrivilegedHelperTools/fseventsd-watchdog` is the set {arm64, x86_64}.
    - Then `pkgutil --expand` both packages to `<x>` and `<y>` and run the three unfiltered `._` / no-Bom checks from B3, with the component-folder paths. Any `._` entry fails the job with `fseventsd-watchdog: the package contains AppleDouble ._ entries`.
    - Then `cargo test --locked --test pkg_build`.
- Required checks: the job names change from today's single `CI checks` job to `test (…)`, `coverage` and `package`. After PR B merges, the user updates the required status checks of `main`'s branch protection to the new names; B6 RELEASING.md says so (needle `required status checks`).
- Contract-test policy (§7): if an OS contract test fails on one image only, file a bead and skip that test on that image. `ImageOS` alone cannot tell `macos-15` from `macos-15-intel`, so the skip matches both `ImageOS` and `std::env::consts::ARCH`: `if std::env::var("ImageOS").as_deref() == Ok("<imageos>") && std::env::consts::ARCH == "<arch>" { eprintln!("skipped on <imageos>/<arch>: <bead id>"); return; }`. Never skip silently. This applies only if CI shows the failure.

- [ ] **Step 0: Early `._` probe (run before B4's other steps, right after B3).** Push the PR B branch as a draft PR with one temporary `ci.yml` job, `package-probe`, on `macos-latest`. It runs `scripts/build-pkg.sh` unsigned on the cargo-built binary, `pkgutil --expand`, then `lsbom -s <x>/component.pkg/Bom` and `find <x> <y> -name '._*'`, and **prints** whether any `._` entries exist; it does not fail. The probe runs on `macos-latest` only and does not cover the `macos-26` `sign` path; if the `sign` job's unfiltered check fails at H1, the same stop-and-report applies. If it shows `._` entries, stop and report before the rest of PR B. The probe job is replaced by the `package` job in Step 3.
- [ ] **Step 1: Failing tests:**
  - `tests/repo.rs`:
    - `shipped_dependencies_are_libc_only`: the `[dependencies]` table keys are exactly `["libc"]`.
    - `toolchain_file_pins_version_components_targets`: the exact values above.
  - `tests/workflows.rs` (helpers: `load(path) -> Yaml`, `all_workflows()` = every `.github/workflows/*.yml`, `steps(job)`, `runs(job)`):
    - `every_action_is_pinned_to_a_sha`: each `uses:` matches `@[0-9a-f]{40}$`, across all workflows present.
    - `every_workflow_declares_permissions`.
    - `no_expressions_inside_run`: no `${{` in any `run:` value of any workflow (stricter than the spec's `github.`/`steps.`/`inputs.` list).
    - `every_checkout_drops_credentials`: `persist-credentials: false`.
    - `ci_runs_three_images_and_coverage_on_latest`.
    - `ci_requires_shellcheck`: the env var and the install step.
    - `ci_runs_on_pushes_to_main`: `on.push.branches` contains `main`. The release CI-passed check (B5) looks for an `event=push`, `branch=main` run.
    - `ci_uses_the_toolchain_file`.
    - `ci_builds_an_unsigned_package`: the `build-pkg.sh` call has exactly 3 arguments; the file contains no `secrets.`; the package job's run text contains `pkgutil --expand-full`, `lipo -archs`, `component.pkg/Bom` (`lsbom -s`), `find … -name '._*'`, and `test ! -e` on `uninstall-component.pkg/Bom` and `uninstall-component.pkg/Payload`. It also contains `component.pkg/Payload/Library/PrivilegedHelperTools/fseventsd-watchdog` for the `lipo` check. No `package-probe` job remains.
- [ ] **Step 2:** FAIL. **Step 3:** implement; run `cargo update -p yaml-rust2` only as needed for the lock file.
- [ ] **Step 4:** `cargo test` → PASS. Push and confirm all three CI images are green; apply the contract-test policy if needed.
- [ ] **Step 5:** Commit `ci: pinned toolchain, three-image matrix, enforced shellcheck, unsigned package job`.

### Task B5: Release workflow (§6, DC10)

**PR:** B. **Depends on:** B3, B4. **Safety:** S1–S6. The only shell a test runs from this file is the tag-kind step's `run:` (builtins only, after `assert_not_root()`, `env_clear()`).
**Files:** Create `.github/workflows/release.yml`. Modify `tests/workflows.rs`.

**Interfaces — Produces** (`on: push: tags: ["v*.*.*"]` only; top-level `permissions: {}`; context values reach `run:` only through step `env:`):
- **`build`** (`runs-on: macos-26`; `permissions: contents: read, actions: read`; no environment, no secrets, no caches; outputs `kind`, `version`):
  - Step 1 `id: tag`, env `TAG: ${{ github.ref_name }}`: release regex → `kind=release`; trial regex → `kind=trial`; else `echo "fseventsd-watchdog: tag ${TAG} is neither a release tag (v1.2.3) nor a trial tag (v1.2.3-dryrun.1); see docs/RELEASING.md" >&2; exit 1`. It writes `kind=`, `version=` (the `X.Y.Z` part) and `tag=` (the validated tag) to `$GITHUB_OUTPUT`. Job outputs: `kind`, `version`, `tag`.
  - Then: `sw_vers` and `xcodebuild -version`. Checkout (`fetch-depth: 0`, `persist-credentials: false`).
  - A checks step:
    - The Cargo version equals `version`.
    - `git merge-base --is-ancestor "$SHA" origin/main`.
    - The CI-passed check: `gh api "repos/${REPO}/actions/workflows/ci.yml/runs?event=push&branch=main&head_sha=${SHA}"` has a run with `conclusion == "success"`. Otherwise: `fseventsd-watchdog: CI on main has not passed for ${SHA}; tag only after CI on main is green, then re-run this workflow`.
    - Tag re-fetch: `git -c "http.https://github.com/.extraheader=AUTHORIZATION: basic $(printf 'x-access-token:%s' "$GH_TOKEN" | base64)" fetch --force origin "refs/tags/${TAG}:refs/tags/${TAG}"`. The token header is scoped to this one command. The repo is public before any run (decision 14 A), so the header is not needed for access; it is kept because it is harmless and the tests already pin it.
    - `git cat-file -t "$TAG"` is `tag`.
    - Env: `GH_TOKEN: ${{ github.token }}`, `SHA: ${{ github.sha }}`, `REPO: ${{ github.repository }}`, `TAG`.
  - `rustup toolchain install`. `cargo build --release --locked --target aarch64-apple-darwin` and `--target x86_64-apple-darwin` with env `MACOSX_DEPLOYMENT_TARGET: "15.0"`. `lipo -create` into `$RUNNER_TEMP/universal/`. Assert the archs set. *Then* `cargo test --locked`. Upload the artifact `unsigned-binary`.
- **`sign`** (`needs: build`, `if: needs.build.outputs.kind == 'release' || needs.build.outputs.kind == 'trial'`, `environment: release`, `permissions: contents: read`, `runs-on: macos-26`; only checkout, download-artifact and upload-artifact actions; no caches; no `set -x`). It never reads the raw ref: its steps get `TAG: ${{ needs.build.outputs.tag }}` and `VERSION: ${{ needs.build.outputs.version }}`, and the trial artifact name uses `needs.build.outputs.tag`. `download-artifact` drops the execute bit; that is harmless, because `codesign` needs no `+x` and `build-pkg.sh` installs the binary `-m 0755`.
  - Keychain step: decode the p12s/p8 into `$RUNNER_TEMP` with `umask 077`; `security create-keychain` with a random password (`openssl rand -hex 24`); `import … -T /usr/bin/codesign -T /usr/bin/productbuild`; `set-key-partition-list -S apple-tool:,apple:`; `list-keychains -d user -s`.
  - `codesign -s "$DEVELOPER_ID_APP_NAME" -f --timestamp -o runtime -i io.github.dsifry.fseventsd-watchdog <bin>`, then `codesign --verify --strict`. Assert `codesign -dv <bin> 2>&1` output contains `flags=0x10000(runtime)`.
  - `scripts/build-pkg.sh "$VERSION" <bin> "$RUNNER_TEMP/dist" "$DEVELOPER_ID_INSTALLER_NAME"`.
  - For each package: `xcrun notarytool submit … --key … --key-id … --issuer … --wait --output-format json`; if not `Accepted`, `xcrun notarytool log <id>` and exit 1. Then `xcrun stapler staple`.
  - Verify: `pkgutil --check-signature` output contains `($DEVELOPER_TEAM_ID)`; `xcrun stapler validate`; `spctl -a -vv -t install` output contains `accepted` and `Notarized Developer ID`; `pkgutil --expand` both packages and run B3's three unfiltered checks with component-folder paths (`lsbom -s <x>/component.pkg/Bom`, `find <x> <y> -name '._*'` empty, no `uninstall-component.pkg/Bom` or `Payload`); `shasum -a 256` each package to the log.
  - Trial (`if: needs.build.outputs.kind == 'trial'`): upload-artifact `name: fseventsd-watchdog-${{ needs.build.outputs.tag }}-signed`, `retention-days: 7`, then echo `Trial run passed: signed and notarized; no release created; delete the tag (see docs/RELEASING.md)`.
  - Release: `shasum -a 256 fseventsd-watchdog.pkg Uninstall-fseventsd-watchdog.pkg > SHA256SUMS`; upload artifact `signed`.
  - `if: always()` cleanup: `security delete-keychain`, `rm -f` of the decoded key files, restore the search list.
  - Secrets appear only in step-level `env:` of the steps that use them.
- **`publish`** (`needs: [build, sign]`, `if: needs.build.outputs.kind == 'release'`, `permissions: contents: write`, no environment, no secrets): checkout (`persist-credentials: false`); the same tag re-fetch; `git tag -l --format='%(contents)' "$TAG" > "$RUNNER_TEMP/notes.md"`; download `signed`; `gh release create "$TAG" --draft --notes-file "$RUNNER_TEMP/notes.md" --title "fseventsd-watchdog $VERSION" fseventsd-watchdog.pkg Uninstall-fseventsd-watchdog.pkg SHA256SUMS`. `TAG` and `VERSION` come from `needs.build.outputs`. The re-fetch step and the `gh release create` step each have step-level `env: GH_TOKEN: ${{ github.token }}`.

- [ ] **Step 1: Failing tests** (`tests/workflows.rs`):
  - `release_triggers_only_on_version_tags`: `on` keys are exactly `push`, and `push` has only `tags: ["v*.*.*"]`.
  - `tag_kind_step_runs_first_and_gates_sign`: build `steps[0].id == "tag"`; `sign.needs == "build"`; the `sign.if` and `publish.if` strings above.
  - `tag_kind_step_classifies_tags` (Review Focus 4): extract `steps[0].run`; `assert_not_root()`; run `/bin/bash -c` with `env_clear()`, `TAG` and `GITHUB_OUTPUT=<scratch>`. `v0.2.0` → `kind=release`, `version=0.2.0`. `v0.2.0-dryrun.1` → `kind=trial`, `version=0.2.0`. `v10.20.30-dryrun.12` → trial `10.20.30`. Each of `v0.2`, `v0.2.0.1`, `0.2.0`, `v0.2.0-rc.1`, `v0.2.0-dryrun.`, `v0.2.0-dryrun.1x`, `"v0.2.0\n"` and `""` → exit 1, stderr equals the exact message, output file empty.
  - `build_job_checks_version_main_ci_and_annotation`: run texts contain `merge-base --is-ancestor`, `actions/workflows/ci.yml/runs`, `event=push`, `branch=main`, `head_sha=`, `git cat-file -t`, the re-fetch refspec, the Cargo-version comparison.
  - `build_job_has_read_only_permissions_and_no_secrets`: exactly `{contents: read, actions: read}`; no `environment`; no `secrets.` in the job.
  - `release_build_comes_before_cargo_test`: indices of the two `cargo build --release --locked --target` steps, `lipo -create` and the archs assertion are all below the index of `cargo test --locked`. `MACOSX_DEPLOYMENT_TARGET` is `"15.0"`. `runs-on: macos-26` in `build` and `sign`. `sw_vers` and `xcodebuild -version` present.
  - `secrets_only_in_sign_step_env`: every `secrets.` occurrence in the file sits in a step-level `env:` of a `sign` step. The set of names equals the seven. No workflow- or job-level `env` mentions `secrets.`.
  - `release_uses_no_caches`: no `actions/cache`, `Swatinem/rust-cache` or `cache:` key.
  - `sign_never_reads_the_raw_ref`: the serialized `sign` job contains no `github.ref` (which also covers `github.ref_name`). Its `TAG` env is `${{ needs.build.outputs.tag }}`.
  - `sign_job_signs_notarizes_and_verifies`: `environment: release`; permissions exactly `{contents: read}`; the codesign flags; `--verify --strict`; `--wait`; `notarytool log`; `stapler staple`; `pkgutil --check-signature`; `DEVELOPER_TEAM_ID`; `stapler validate`; `spctl -a -vv -t install`; `codesign -dv` with `2>&1`; `component.pkg/Bom`, `find … -name '._*'` and `uninstall-component.pkg/Bom`/`Payload`; `shasum -a 256`; no `set -x`; `uses:` limited to checkout, download-artifact and upload-artifact.
  - `cleanup_always_deletes_keychain_and_keys`: a step with `if: always()` containing `security delete-keychain`, `rm -f` of the decoded key files, and `security list-keychains -d user -s` (restoring the search list).
  - `sign_keychain_setup`: the decode step contains `umask 077` and `security set-key-partition-list -S apple-tool:,apple:`.
  - `build_uploads_the_unsigned_binary`: `build` has an `actions/upload-artifact` step named `unsigned-binary`, after the `cargo test --locked` step; `sign` downloads `unsigned-binary`.
  - `trial_run_uploads_for_7_days_and_creates_no_release`: the trial upload step has `retention-days: 7` and the exact echo line. No `gh release` and no release action in `build` or `sign`.
  - `publish_makes_a_draft_from_the_annotated_tag`: `contents: write`; no `environment`; no `secrets.`; `--draft`; `--notes-file`; the three fixed file names; the re-fetch. The re-fetch step's and the `gh release create` step's `env` each have `GH_TOKEN: ${{ github.token }}`.
- [ ] **Step 2:** FAIL. **Step 3:** write `release.yml` (pin SHAs as in B4). **Step 4:** PASS. **Step 5:** Commit `ci: tag-triggered release workflow with trial tags (DC10)`.

### Task B6: `docs/RELEASING.md` and version 0.2.0

**PR:** B. **Depends on:** B5. **Safety:** S1–S6.
**Files:** Create `docs/RELEASING.md`. Modify `tests/workflows.rs`, `Cargo.toml` (`version = "0.2.0"`, DA-6), `Cargo.lock`.

**Interfaces — Produces:** RELEASING.md, step by step, with the content of §6's RELEASING list:
- certificates and `.p12` export; the Developer-role API key; secrets and variables (with the identity-name example);
- the `release` environment (reviewer, `v*.*.*` deployment rule, check the SHA before approving); immutable releases; the tag ruleset; `main` protection; fork-PR approval;
- before H1: the repository must already be public. Required reviewers on a private repository's environment need GitHub Enterprise (decision 14 A);
- the trial run (exact commands, verify-only: never install the trial package); cutting a release (`git tag -a`); the H3 checklist, ordered exactly as in this plan's H3, with the DA-8 delete-the-draft path; redoing a draft (delete the draft and tag) versus a published release (immutable, so the tag cannot be reused: bump the patch version); withdrawing a release; expiry, rotation and revocation.

- [ ] **Step 1: Failing test** `releasing_doc_covers_required_items` (needles):
  - certificates and keys: `Developer ID Application`, `Developer ID Installer`, `.p12`, `Developer` role, `App Store Connect`, the 7 secret names and 3 variable names;
  - environment and repository settings: `required reviewer`, `v*.*.*`, `commit SHA`, `immutable releases`, `ruleset`, `force-push`, `fork`;
  - public first: `must be public`, `GitHub Enterprise`;
  - `required status checks` (the new CI job names);
  - trial run: `-dryrun.1`, `git push --delete origin v`, `git tag -d v`, `Team is not yet configured for notarization`, `do not install the trial package`, `pkgutil --check-signature`, `spctl -a -vv -t install`, `xcrun stapler validate`, `cancel`;
  - `h3_checklist_is_ordered` (same test file): these needles appear in this order in RELEASING.md:
    1. `upgrade over the old-path source install`
    2. `reinstall the same version`
    3. `uninstall package`
    4. `fresh install`
    5. `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`
    6. `install again`
    7. `approval step`
    8. `delete the draft`
  - releasing: `git tag -a`, `draft`, `delete the draft`, `bump the patch version`, `cannot be reused` (with immutable releases, a published release's tag cannot be reused, so redoing a published release always means bumping the patch version; deleting and re-tagging is only for an unpublished draft), `Background Items Added`, `Login Items`, `--check`, `withdraw`, `expire`, `rotate`, `revoke`.
- [ ] **Step 2:** FAIL. **Step 3:** write the doc and bump the version. **Step 4:** `cargo test` (incl. `tests/cli.rs` version test) → PASS.
- [ ] **Step 5:** Commit `docs: RELEASING.md; version 0.2.0`.

### Task B7: PR B gate

- [ ] fmt, clippy, `cargo test`, coverage, `FSW_REQUIRE_SHELLCHECK=1 cargo test` → pass locally.
- [ ] `/self-reflect`; commit its approved output.
- [ ] Open PR B (refs #3). CI green on `macos-latest`, `macos-15` and `macos-15-intel`, plus `coverage` and `package`. `release.yml` does not run on a PR, by design.

**H1 (user, after PR B merges *and* after H2 has made the repo public, decision 14 A; agents never perform it):** create certificates, the Developer-role API key, secrets, variables, the `release` environment and the tag ruleset per `docs/RELEASING.md`. Then push the annotated trial tag `v0.2.0-dryrun.1` once CI on `main` is green, approve the run, download `fseventsd-watchdog-v0.2.0-dryrun.1-signed`, and **verify without installing**:
- run `pkgutil --check-signature` (the Team ID is right), `spctl -a -vv -t install` (accepted, Notarized Developer ID) and `xcrun stapler validate` on both packages;
- optionally open the installer to look at the panes, then **cancel**.

Then delete the tag (DC10). The trial package is **not** installed: the first real install is H3's upgrade over the old-path source install. H1 also exposes whether `rustup toolchain install` works on the `macos-26` image (assumed); if it does not, stop and report.

---

## PR C: page, `pages.yml`, README (§8, §9); the H2 list (C5) is delivered separately and early

*(Task C1 moved to PR A as Task A0, so LICENSE is on `main` before H2 and before any tag.)*

### Task C2: Project page `site/` (§8)

**PR:** C. **Depends on:** B2 (pane links checked). **Safety:** S1–S6.
**F1 placeholder:** the page ships with two clearly marked placeholders, `TEAM-ID-PLACEHOLDER` (shown in the trust section and the verify command's expected output) and `DEVELOPER-NAME-PLACEHOLDER` (the name the Background Items notice shows). Task C7 replaces them with the user's values before H4.
**Files:** Create `site/index.html`, `site/style.css`, `tests/site.rs`.

**Interfaces — Produces:**
- One page; no JavaScript, trackers or external fonts; no version, hash or run id. `<h2>` parts with ids `problem`, `is-this-you`, `what-it-does`, `trust`, `what-youll-see`, `check`, `install-failed`, `updating`, `uninstall`, in §8 order.
- Content per §8 items 1–7. The supported symptoms only (DA3). Notarization is described as an automated malware scan, not a review.
- Accessibility: semantic headings, `:focus-visible` outline, contrast ≥ 4.5:1, descriptive link text, readable without CSS.

- [ ] **Step 1: Failing tests** (`tests/site.rs`):
  - `download_button_and_links`: the exact `https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/fseventsd-watchdog.pkg` with text `Download installer (.pkg, macOS 15 or later)`; `Apple silicon and Intel`; `GPL-3.0`; the repo URL; `/releases`; `Not sure you need it?` linking `#is-this-you`.
  - `required_sections_by_id`: the 9 ids as `<h2 id="…">`.
  - `trust_section`: `pkgutil --check-signature ~/Downloads/fseventsd-watchdog.pkg`, the Team ID slot, `notariz`, `SHA256SUMS`, `actions/workflows/release.yml`. The Team ID slot is either `TEAM-ID-PLACEHOLDER` or a value matching `[A-Z0-9]{10}`.
  - `page_placeholders_filled_for_launch`: only when `FSW_RELEASE_PAGE=1` is set, the page contains neither `TEAM-ID-PLACEHOLDER` nor `DEVELOPER-NAME-PLACEHOLDER`, and the Team ID slot matches `[A-Z0-9]{10}`. Without the variable the test only checks that each slot holds either its placeholder or a real value. CI does not set the variable; C7 runs it locally.
  - `updating_and_uninstall`: `/Library/PrivilegedHelperTools/fseventsd-watchdog --version`, `https://github.com/dsifry/fseventsd-watchdog/releases.atom`, the exact uninstall-package URL, `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`, `scripts/uninstall.sh`.
  - `install_failed_section`: `Login Items & Extensions`, `Installer Log`, `Show All Logs`, `fseventsd-watchdog:`.
  - `hixie_and_footer`: `Hixie`, `not affiliated with Apple`, `849819`.
  - `what_youll_see_cost_and_when_to_uninstall`: `Background Items Added`, `again after an upgrade`, `turn it back on`, `Time Machine`, `deep scan`, `Apple ships a fix`.
  - `no_overclaiming`: no `Spotlight`, `Time Machine stall`, `Apple-approved`, `reviewed by Apple`.
  - `every_linked_anchor_exists`: every `dsifry.github.io/fseventsd-watchdog/#<id>` in `pkg/**`, `src/types.rs`, `README.md` and `site/index.html` names an existing id.
  - `no_external_scripts_fonts_or_trackers`: no `<script`, no `@import`, no `fonts.googleapis`, no `<link` to another host, and every `src=` is relative.
- [ ] **Steps 2–5:** FAIL; write the page; PASS; commit `feat: project page`.

### Task C3: `pages.yml` (§8)

**PR:** C. **Depends on:** B4 (workflow tests), C2. **Safety:** S1–S6.
**Files:** Create `.github/workflows/pages.yml`. Modify `tests/workflows.rs`.

**Interfaces — Produces:**
- `on: workflow_dispatch` and `push: branches: [main], paths: ["site/**"]`. Top-level `permissions: {}`.
- Job `deploy`: `if: github.event_name == 'workflow_dispatch' || vars.PAGES_ENABLED == 'true'`, `permissions: pages: write, id-token: write, contents: read`, `environment: github-pages`.
- Steps: checkout (`persist-credentials: false`) → `actions/upload-pages-artifact` (`path: site`) → `actions/deploy-pages`, each SHA-pinned.
- Note N4 explains why the push trigger ships now behind the gate.

- [ ] **Step 1: Failing test** `pages_workflow_is_dispatch_or_gated`: triggers exactly as above; the `deploy.if` string; permissions; `path: site`. The cross-workflow tests from B4 now cover it automatically.
- [ ] **Steps 2–5:** FAIL; write; PASS; commit `ci: GitHub Pages workflow, gated on PAGES_ENABLED`.

### Task C4: README rewrite (§9)

**PR:** C. **Depends on:** A5, C2. **Safety:** S1–S6.
**Files:** Modify `README.md`, `tests/scripts.rs` (`readme_covers_the_required_items`).

**Interfaces — Produces:** sections in this order:
1. A top **Install**: the download link and `first signed release coming soon` until the first publish, pointing to the source route.
2. **Build from source**: today's Terminal route with the new paths.
3. **Signed and notarized releases**: the Team ID verify command, plus the build-yourself trust note for source users.
4. **Check it's working**, **If the install fails**, **Updating** and **Uninstall** for both routes, with the same content as the page's `#check`…`#uninstall` parts.
5. A licence line.

- [ ] **Step 1: Failing test:** add these needles and keep every existing needle that is still true:
  - Install and trust: `Install`, `releases/latest/download/fseventsd-watchdog.pkg`, `first signed release coming soon`, `Build from source`, `Signed and notarized releases`, `pkgutil --check-signature`, `not signed`.
  - Failed install: `Show All Logs`, `fseventsd-watchdog:`.
  - Updating and uninstall: `--version`, `releases.atom`, `Uninstall-fseventsd-watchdog.pkg`, `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`, `./scripts/uninstall.sh`.
  - Licence: `GPL-3.0-or-later`.
  - Old needles are replaced only where the route changed (e.g. `./scripts/install.sh` stays, under Build from source).
- [ ] **Steps 2–5:** FAIL; rewrite; PASS; commit `docs: README for the package and source routes`.

### Task C5: H2 content-review list (§9, DoD 6)

**PR:** none. It changes no repo files and is delivered on its own, as early as possible, because H2 (repo public) now comes before H1 (decision 14 A). **Depends on:** none for collecting the list; delivering it for H2 waits until PR A (with LICENSE) has merged. It can start before or alongside PR A. **Safety:** S1–S6. Read-only commands only. Nothing is deleted, rewritten or made public.

- [ ] Collect what becomes public:
  - that `LICENSE` is on `main` (PR A, Task A0, merged); H2 waits for it;
  - `docs/` and `.beads/` file lists;
  - `git for-each-ref` (all branches and tags) and `git ls-remote origin` (including `refs/pull/*`, and whether `refs/dolt/data` is on `origin`);
  - whether `bd` sync is configured to push `refs/dolt/data` to `origin`;
  - Actions runs and artifacts (`gh run list --limit 200`, `gh api repos/{owner}/{repo}/actions/artifacts`);
  - issues and PRs with comment counts (`gh issue list --state all`, `gh pr list --state all`);
  - `git log --all --format='%ae' | sort -u`.
- [ ] Secret scan: `gitleaks detect --source . --log-opts="--all" --redact --report-path <scratchpad>/gitleaks.json` (gitleaks is installed at `/opt/homebrew/bin/gitleaks`). Record the version, the exit code and the finding count.
- [ ] Immediately before the user flips the repo (H2), re-run the gitleaks scan, `git for-each-ref`, `git ls-remote origin` and the author-email list. Put the snapshot date and time at the top of the delivered list, and report any difference from the first run. Going public early also stops macOS CI minutes being billed (see B4).
- [ ] Deliver the list and the scan result to the user (a chat summary; copied into the PR C description later for the record). Any item needing removal or rewriting is a decision request to the user. **H2 (user):** decide, then flip the repo to public (DC5). This must happen before H1.

### Task C6: PR C gate

- [ ] fmt, clippy, `cargo test`, coverage, shellcheck → pass. `/self-reflect`, then commit. Open PR C (refs #3). Its description states the `pages.yml` trigger deviation (N4): both triggers ship now, with push gated on `PAGES_ENABLED`, rather than adding push after H4. CI green on all runners.

**H3 (user; needs PR B on `main`, H2 then H1 done; PR C need not be merged):** push the annotated tag `v0.2.0`, approve the `release` run, and test the draft's packages on this Mac (Apple silicon, macOS 26 at least; repeat on Intel and macOS 15 when available). Work through these steps **in order**; the Mac ends with the watchdog installed:
1. **Upgrade** over this Mac's existing old-path source install. Afterwards `/usr/local/libexec/fseventsd-watchdog` is gone, Login Items shows exactly one entry named for the Developer ID holder, and `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check` prints `OK`.
2. **Reinstall the same version**; `--check` prints `OK`.
3. **Uninstall package** (`Uninstall-fseventsd-watchdog.pkg`). Afterwards nothing is installed (no binary, helper or plist; the job is not loaded), and the log and lock folder are kept.
4. **Fresh install** (required) → `--check` prints `OK`.
5. **Terminal uninstall:** `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`. Afterwards nothing is installed; the log and lock folder are kept.
6. **Install again** → `--check` prints `OK`.
7. **DA-8:** was any approval step needed beyond the Background Items notice? If yes, do **not** publish. A published release is immutable, so: delete the draft and the tag, fix the Conclusion pane (B2) and the page's `#what-youll-see` text (C2) in a PR, and re-tag before publishing.

Then publish the release.

**H4 (user; after H3, PR C merged and the C7 PR merged):** enable Pages with source "GitHub Actions", set `PAGES_ENABLED=true`, run `pages.yml` once. DoD 8 is met when the page's Download button fetches the published package. Then close `oxk.74` and issue #3.

### Task C7: README and page after the first release is published (§9 "until the first release is published"; F1)

**PR:** the fourth, small PR (`docs/readme-released`). **Depends on:** H3 (the user has published `v0.2.0`), C4, C2, and the user supplying F1 (Team ID and certificate holder name) as an H4 pre-step. **Safety:** S1–S6. An agent runs it only after the user says the release is published.
**Files:** Modify `README.md`, `tests/scripts.rs`, `site/index.html`.

- [ ] **Step 1: Failing test:** `readme_covers_the_required_items` drops the `first signed release coming soon` needle. It adds an assertion that README does **not** contain `coming soon`, and the needle `Download the installer`.
- [ ] **Step 1b:** `FSW_RELEASE_PAGE=1 cargo test --test site page_placeholders_filled_for_launch` → FAIL (placeholders present).
- [ ] **Step 2:** FAIL. **Step 3:** Replace `TEAM-ID-PLACEHOLDER` and `DEVELOPER-NAME-PLACEHOLDER` in `site/index.html` with the user's values. In README's top Install section, replace the coming-soon paragraph with the live route: download link, open it, enter the password, what the Background Items notice looks like. Keep the source route under "Build from source".
- [ ] **Step 4:** PASS, including `FSW_RELEASE_PAGE=1 cargo test --test site`; run the gate (fmt, clippy, `cargo test`, coverage). **Step 5:** Commit `docs: README and page for the published release`, open the PR, and get CI green on all images. H4 follows its merge.

---

## Dependency summary

| Task | PR | Depends on | Parallel with |
|---|---|---|---|
| A1 hint | A | none | A0, A2 |
| A2 common.sh move | A | none | A1 |
| A3 location move | A | A2 | — |
| A4 assemble + helper | A | A3 | — |
| A5 source route helper | A | A4 | — |
| A0 LICENSE + metadata | A | none | A1, A2 |
| A6 gate | A | A0–A5 | — |
| B1 pre/postinstall | B | A4 | B2 |
| B2 panes + Distribution | B | none | B1 |
| B3 build-pkg | B | B1, B2 | — |
| B4 toolchain + CI | B | B3 | — |
| B5 release.yml | B | B3, B4 | — |
| B6 RELEASING + 0.2.0 | B | B5 | — |
| B7 gate, then H1 | B | B1–B6 | — |
| C2 page (placeholders) | C | B2 | — |
| C3 pages.yml | C | B4, C2 | — |
| C4 README | C | A5, C2 | — |
| C5 H2 list | none (early) | none | anything |
| H2 repo public (user) | — | C5, PR A merged (LICENSE on `main`) | — |
| H1 secrets, environment, trial tag (user) | — | B7 merged (A0 already on `main`), H2 | — |
| C6 gate | C | C2–C4 | — |
| H3 first release (user) | — | H1 | — |
| C7 README + page values | 4th PR | H3, C4, C2, F1 from user | — |
| H4 Pages live (user) | — | C6 merged, C7 merged | — |

## DoD coverage

DoD 1 → A1–A5. DoD 2 → B1–B4. DoD 3 → B4–B6, C3 (Delivery puts `pages.yml` in PR C). DoD 4 → C2. DoD 5 → A0, C4, C7. DoD 6 → C5 (delivered before H2). DoD 7 → A6 (incl. A0), B7, C6, the C7 PR. DoD 8 → in order H2 → H1 → H3 → C7 → H4.

## Open items for the user

- **Decision 13 A (user):** the old location never goes through `plan_removal`. Both uninstall routes call `remove_old_location` after `stop_job`, which skips an unsafe old copy with its message and finishes (A3, A4, A5).
- **Decision 14 A (user):** the repo goes public before the trial run, so the order is C5 → H2 → H1 → H3 → C7 → H4. RELEASING.md states this (B6).
- **F1 (fact, needed before C7 and H4):** the Developer ID Team ID (10 characters) and the certificate holder's name as the Background Items notice shows it (DA-7). Until then the page carries placeholders, and `FSW_RELEASE_PAGE=1` makes the test fail while they remain.
- **N1:** `fail_closed` in package scripts prints only the spec's sentence, not the launchctl status, to keep the one-sentence rule. Source scripts keep today's detailed text.
- **N2:** spec §6 refers to the re-fetch "as in `sign` step 6", but it is described under `publish`; the plan uses that command. The scoped token header on the re-fetch is harmless and kept; access does not depend on it, because the repo is public first (decision 14 A).
- **Delivery deviation:** LICENSE and the Cargo metadata moved from PR C to PR A (Task A0), so LICENSE is on `main` before the repo goes public and before any tag.
- **macos-26 toolchain:** the release workflow assumes `rustup` is present on the `macos-26` image. H1 exposes this; if it is not, stop and report.
- **Fourth PR:** Task C7 (`docs/readme-released`) is a fourth, small PR after the first release is published. It removes the README's coming-soon text and fills in the page's Team ID and name placeholders; the spec planned three PRs.
- **N3:** the version bump to 0.2.0 (DA-6) is in PR B, so H1 can run before PR C merges.
- **N4:** `pages.yml` ships with both triggers; the `PAGES_ENABLED` gate keeps push runs inert until H4, so no commit is needed after H4.
