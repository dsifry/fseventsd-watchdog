//! Checks on the GitHub Actions workflows. They cannot run locally, so
//! these tests parse the YAML and pin its security-relevant shape:
//! pinned actions, explicit permissions, no `${{ }}` inside `run:`,
//! checkouts without stored credentials, the CI jobs (§7) and the
//! release workflow (§6, DC10).

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use yaml_rust2::{Yaml, YamlEmitter, YamlLoader};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

const CI: &str = ".github/workflows/ci.yml";
const RELEASE: &str = ".github/workflows/release.yml";
const PAGES: &str = ".github/workflows/pages.yml";

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The single YAML document in `path`.
fn load(path: &Path) -> Yaml {
    let mut docs = YamlLoader::load_from_str(&text(path))
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(docs.len(), 1, "{}: one document", path.display());
    docs.remove(0)
}

/// Every `.github/workflows/*.yml`, sorted by path.
fn all_workflows() -> Vec<(PathBuf, Yaml)> {
    let dir = root().join(".github/workflows");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("workflows folder")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "yml" || x == "yaml"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no workflows found");
    paths
        .into_iter()
        .map(|p| {
            let y = load(&p);
            (p, y)
        })
        .collect()
}

fn ci() -> Yaml {
    load(&root().join(CI))
}

/// The jobs of a workflow, by name.
fn jobs(workflow: &Yaml) -> Vec<(String, &Yaml)> {
    workflow["jobs"]
        .as_hash()
        .expect("jobs is a mapping")
        .iter()
        .map(|(k, v)| (k.as_str().expect("job name").to_string(), v))
        .collect()
}

fn steps(job: &Yaml) -> &[Yaml] {
    job["steps"].as_vec().map_or(&[], Vec::as_slice)
}

/// All `run:` text of a job, joined by newlines.
fn runs(job: &Yaml) -> String {
    steps(job)
        .iter()
        .filter_map(|s| s["run"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every `uses:` value of a workflow: steps and reusable-workflow jobs.
fn uses(workflow: &Yaml) -> Vec<String> {
    let mut found = Vec::new();
    for (_, job) in jobs(workflow) {
        if let Some(u) = job["uses"].as_str() {
            found.push(u.to_string());
        }
        for step in steps(job) {
            if let Some(u) = step["uses"].as_str() {
                found.push(u.to_string());
            }
        }
    }
    found
}

fn s(value: &str) -> Yaml {
    Yaml::String(value.to_string())
}

fn assert_has(what: &str, text: &str, needles: &[&str]) {
    for needle in needles {
        assert!(text.contains(needle), "{what} lacks {needle:?}:\n{text}");
    }
}

fn is_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether a raw `uses:` line ends with `@<sha> # vX.Y.Z`.
fn pinned_with_version_comment(line: &str) -> bool {
    let Some((_, rest)) = line.split_once('@') else {
        return false;
    };
    let Some((sha, comment)) = rest.split_once(" # v") else {
        return false;
    };
    let parts: Vec<&str> = comment.trim_end().split('.').collect();
    is_sha(sha)
        && parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

#[test]
fn every_action_is_pinned_to_a_sha() {
    for (path, workflow) in all_workflows() {
        for u in uses(&workflow) {
            let (_, reference) = u.rsplit_once('@').unwrap_or(("", ""));
            assert!(
                is_sha(reference),
                "{}: {u} is not pinned to a SHA",
                path.display()
            );
        }
        for line in text(&path).lines() {
            let line = line.trim_start().trim_start_matches("- ");
            if let Some(rest) = line.strip_prefix("uses:") {
                assert!(
                    pinned_with_version_comment(rest.trim()),
                    "{}: {line:?} needs `@<sha> # vX.Y.Z`",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn pin_check_rejects_unpinned_forms() {
    let sha = "3d3c42e5aac5ba805825da76410c181273ba90b1";
    assert!(pinned_with_version_comment(&format!("a/b@{sha} # v7.0.1")));
    assert!(!pinned_with_version_comment("a/b@v4"));
    assert!(!pinned_with_version_comment(&format!("a/b@{sha}")));
    assert!(!pinned_with_version_comment(&format!("a/b@{sha} # v7")));
    assert!(!pinned_with_version_comment(&format!(
        "a/b@{} # v7.0.1",
        &sha[1..]
    )));
    assert!(!pinned_with_version_comment(&format!(
        "a/b@{} # v7.0.1",
        sha.to_uppercase()
    )));
    assert!(!pinned_with_version_comment("a/b"));
}

#[test]
fn every_workflow_declares_permissions() {
    for (path, workflow) in all_workflows() {
        assert!(
            !workflow["permissions"].is_badvalue(),
            "{}: no top-level permissions",
            path.display()
        );
    }
    let ci = ci();
    let permissions = ci["permissions"].as_hash().expect("ci permissions mapping");
    assert_eq!(permissions.len(), 1);
    assert_eq!(ci["permissions"]["contents"], s("read"));
}

#[test]
fn no_expressions_inside_run() {
    for (path, workflow) in all_workflows() {
        for (name, job) in jobs(&workflow) {
            let text = runs(job);
            assert!(
                !text.contains("${{"),
                "{}: job {name} has ${{{{ inside run:",
                path.display()
            );
        }
    }
}

#[test]
fn every_checkout_drops_credentials() {
    let mut checkouts = 0;
    for (path, workflow) in all_workflows() {
        for (name, job) in jobs(&workflow) {
            for step in steps(job) {
                let is_checkout = step["uses"]
                    .as_str()
                    .is_some_and(|u| u.starts_with("actions/checkout@"));
                if is_checkout {
                    checkouts += 1;
                    assert_eq!(
                        step["with"]["persist-credentials"],
                        Yaml::Boolean(false),
                        "{}: job {name} checkout keeps credentials",
                        path.display()
                    );
                }
            }
        }
    }
    assert!(checkouts > 0, "no checkout steps found");
}

#[test]
fn ci_runs_three_images_and_coverage_on_latest() {
    let ci = ci();
    let names: Vec<String> = jobs(&ci).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["test", "coverage", "package"]);

    let test = &ci["jobs"]["test"];
    assert_eq!(
        test["strategy"]["matrix"]["os"],
        Yaml::Array(vec![s("macos-latest"), s("macos-15"), s("macos-15-intel")])
    );
    assert_eq!(test["runs-on"], s("${{ matrix.os }}"));
    assert_eq!(test["strategy"]["fail-fast"], Yaml::Boolean(false));
    assert_has(
        "test job",
        &runs(test),
        &[
            "cargo fmt --all --check",
            "cargo clippy --all-targets -- -D warnings",
        ],
    );
    assert_eq!(
        step_runs(test)
            .iter()
            .filter(|r| r.trim() == "cargo test --locked")
            .count(),
        1,
        "the test job has no step whose run is exactly `cargo test --locked`"
    );

    let coverage = &ci["jobs"]["coverage"];
    assert_eq!(coverage["runs-on"], s("macos-latest"));
    let tools: Vec<&str> = steps(coverage)
        .iter()
        .filter(|st| {
            st["uses"]
                .as_str()
                .is_some_and(|u| u.starts_with("taiki-e/install-action@"))
        })
        .filter_map(|st| st["with"]["tool"].as_str())
        .collect();
    assert_eq!(tools, ["cargo-llvm-cov"]);
    assert_has(
        "coverage job",
        &runs(coverage),
        &[
            ".enforcement.command",
            "read -ra CMD_ARRAY <<< \"$CMD\"",
            "\"${CMD_ARRAY[@]}\"",
        ],
    );

    assert_eq!(ci["jobs"]["package"]["runs-on"], s("macos-latest"));
}

const INTEL: &str = "macos-15-intel";

/// The `shellcheck` flag the matrix `include` gives image `os`.
fn shellcheck_flag(test: &Yaml, os: &str) -> Yaml {
    let include = test["strategy"]["matrix"]["include"]
        .as_vec()
        .expect("matrix.include");
    let entries: Vec<&Yaml> = include.iter().filter(|e| e["os"] == s(os)).collect();
    assert_eq!(entries.len(), 1, "one matrix.include entry for {os}");
    entries[0]["shellcheck"].clone()
}

/// Shellcheck is installed and required on every arm64 image. On the
/// Intel image Homebrew has no shellcheck bottle and builds ghc from
/// source (about an hour), so there it is neither installed nor required;
/// fmt, clippy and the tests still run there.
#[test]
fn ci_requires_shellcheck_except_on_intel() {
    let ci = ci();
    let test = &ci["jobs"]["test"];
    let images = test["strategy"]["matrix"]["os"]
        .as_vec()
        .expect("matrix.os");
    for image in images {
        let os = image.as_str().expect("image name");
        let want = if os == INTEL { "0" } else { "1" };
        assert_eq!(
            shellcheck_flag(test, os),
            s(want),
            "shellcheck flag of {os}"
        );
    }
    let include = test["strategy"]["matrix"]["include"]
        .as_vec()
        .expect("matrix.include");
    assert_eq!(include.len(), images.len(), "an include entry per image");
    // The flag is not part of the check name: required checks are
    // `test (<image>)`.
    assert_eq!(test["name"], s("test (${{ matrix.os }})"));
    assert_eq!(
        test["env"]["FSW_REQUIRE_SHELLCHECK"],
        s("${{ matrix.shellcheck }}")
    );

    let all = steps(test);
    let installs: Vec<usize> = (0..all.len())
        .filter(|&i| {
            all[i]["run"]
                .as_str()
                .is_some_and(|r| r.contains("shellcheck"))
        })
        .collect();
    assert_eq!(installs.len(), 1, "one shellcheck install step");
    let install = &all[installs[0]];
    assert_eq!(
        install["run"].as_str().map(str::trim),
        Some("brew install shellcheck")
    );
    assert_eq!(install["if"], s("matrix.shellcheck == '1'"));
    let cargo_test = run_index(test, "cargo test --locked");
    assert!(
        installs[0] < cargo_test,
        "shellcheck is installed after the tests"
    );
    // Nothing else is conditional: Intel still runs fmt, clippy and tests.
    for (i, st) in all.iter().enumerate() {
        if i != installs[0] {
            assert!(st["if"].is_badvalue(), "test step {i} is conditional");
        }
    }
}

const RUST_CACHE: &str = "Swatinem/rust-cache";
const SAVE_ON_MAIN: &str = "${{ github.ref == 'refs/heads/main' }}";

/// Every CI job that runs cargo restores a cache right after the
/// toolchain install; only pushes to main save one (decision 1A).
#[test]
fn ci_caches_cargo_and_saves_only_on_main() {
    let ci = ci();
    for (name, job) in jobs(&ci) {
        let all = steps(job);
        let caches: Vec<usize> = (0..all.len())
            .filter(|&i| {
                all[i]["uses"]
                    .as_str()
                    .is_some_and(|u| u.starts_with(&format!("{RUST_CACHE}@")))
            })
            .collect();
        assert_eq!(caches.len(), 1, "job {name}: one rust-cache step");
        let cache = &all[caches[0]];
        assert_eq!(
            cache["with"]["save-if"],
            s(SAVE_ON_MAIN),
            "job {name}: save-if"
        );
        // Directly after the toolchain install, so before any cargo
        // (ci_uses_the_toolchain_file puts that install before cargo).
        let toolchain = run_index(job, "rustup toolchain install");
        assert_eq!(
            caches[0],
            toolchain + 1,
            "job {name}: the cache step follows the toolchain install"
        );
    }
}

/// A release is built from scratch: no step of release.yml restores or
/// saves a cache of any kind.
#[test]
fn release_uses_no_cache() {
    let wf = release();
    for (name, job) in jobs(&wf) {
        for st in steps(job) {
            if let Some(u) = st["uses"].as_str() {
                let lower = u.to_ascii_lowercase();
                assert!(
                    !lower.starts_with("actions/cache") && !lower.contains("rust-cache"),
                    "release job {name} uses a cache: {u}"
                );
            }
            if let Some(with) = st["with"].as_hash() {
                for key in with.keys() {
                    let key = key.as_str().expect("with key");
                    assert!(
                        !key.to_ascii_lowercase().contains("cache"),
                        "release job {name} sets a cache input: {key}"
                    );
                }
            }
        }
    }
}

/// The `run` text of each step of `job` that has one, in order.
fn step_runs(job: &Yaml) -> Vec<&str> {
    steps(job)
        .iter()
        .filter_map(|st| st["run"].as_str())
        .collect()
}

const UNINSTALL_PAYLOAD_ERROR: &str =
    "echo \"fseventsd-watchdog: the uninstall package has a payload; it must have none\" >&2";

#[test]
fn every_workflow_runs_bash_and_explains_its_failures() {
    for (path, wf) in all_workflows() {
        // `shell: bash` is `bash --noprofile --norc -eo pipefail {0}`.
        assert_eq!(
            wf["defaults"]["run"]["shell"],
            s("bash"),
            "{}: defaults.run.shell",
            path.display()
        );
        // A bare `test` that fails stops the step with no message.
        for (_, job) in jobs(&wf) {
            for line in runs(job).lines() {
                assert!(
                    !line.trim_start().starts_with("test "),
                    "{}: a bare test with no message: {line}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn ci_runs_on_pushes_to_main() {
    let ci = ci();
    let branches = ci["on"]["push"]["branches"]
        .as_vec()
        .expect("on.push.branches");
    assert!(branches.contains(&s("main")));
    assert!(!ci["on"]["pull_request"].is_badvalue());
}

#[test]
fn ci_uses_the_toolchain_file() {
    let ci = ci();
    for u in uses(&ci) {
        assert!(
            !u.contains("rust-toolchain"),
            "{u}: toolchain comes from the file"
        );
    }
    for (name, job) in jobs(&ci) {
        let runs: Vec<&str> = steps(job)
            .iter()
            .filter_map(|st| st["run"].as_str())
            .collect();
        let install = runs
            .iter()
            .position(|r| r.lines().any(|l| l.trim() == "rustup toolchain install"))
            .unwrap_or_else(|| panic!("job {name} has no `rustup toolchain install`"));
        let first_cargo = runs
            .iter()
            .position(|r| r.contains("cargo "))
            .unwrap_or(usize::MAX);
        assert!(install < first_cargo, "job {name} runs cargo first");
    }
}

/// `line` split into shell words on whitespace, with double quotes
/// removed and double-quoted text kept whole. A word that is only quotes
/// (`""`) is still a word: whether a word has started is tracked apart
/// from its content.
fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    assert!(!quoted, "unbalanced double quote in {line:?}");
    if started {
        words.push(word);
    }
    words
}

#[test]
fn shell_words_keeps_empty_quoted_arguments() {
    assert_eq!(shell_words("a  \"b c\"\td"), ["a", "b c", "d"]);
    assert_eq!(shell_words("x A B C \"\""), ["x", "A", "B", "C", ""]);
    assert_eq!(shell_words("x \"\" B"), ["x", "", "B"]);
    assert_eq!(shell_words("x \"$v\"\"\"y"), ["x", "$vy"]);
    assert!(shell_words("   ").is_empty());
}

/// The arguments of the `scripts/build-pkg.sh` call in `text`.
fn build_pkg_arguments(text: &str) -> Vec<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("scripts/build-pkg.sh "))
        .expect("a scripts/build-pkg.sh call");
    let mut words = shell_words(line);
    words.remove(0);
    words
}

#[test]
fn ci_builds_an_unsigned_package() {
    let raw = text(&root().join(CI));
    assert!(!raw.contains("secrets."), "ci.yml must not read secrets");
    assert!(!raw.contains("package-probe"), "the probe job is gone");

    let ci = ci();
    let package = &ci["jobs"]["package"];
    let run = runs(package);
    assert_eq!(
        build_pkg_arguments(&run),
        [
            "$version",
            "$RUNNER_TEMP/universal/fseventsd-watchdog",
            "$RUNNER_TEMP/dist",
        ]
    );
    assert_has(
        "package job",
        &run,
        &[
            "--target aarch64-apple-darwin --release --locked",
            "--target x86_64-apple-darwin --release --locked",
            "lipo -create",
            "lipo -archs",
            "pkgutil --expand-full",
            "component.pkg/Payload/Library/PrivilegedHelperTools/fseventsd-watchdog",
            "pkgutil --expand ",
            "lsbom -s",
            "component.pkg/Bom",
            "-name '._*'",
            "[ -e \"$y/uninstall-component.pkg/Bom\" ]",
            "[ -e \"$y/uninstall-component.pkg/Payload\" ]",
            UNINSTALL_PAYLOAD_ERROR,
            "fseventsd-watchdog: the package contains AppleDouble ._ entries",
            "cargo test --locked --test pkg_build",
        ],
    );
}

// ---------------------------------------------------------------------
// The release workflow (§6, DC10).
// ---------------------------------------------------------------------

const TAG_ERROR_TAIL: &str =
    " is neither a release tag (v1.2.3) nor a trial tag (v1.2.3-dryrun.1); see docs/RELEASING.md\n";
const IF_SIGNABLE: &str =
    "needs.build.outputs.kind == 'release' || needs.build.outputs.kind == 'trial'";
const IF_RELEASE: &str = "needs.build.outputs.kind == 'release'";
const IF_TRIAL: &str = "needs.build.outputs.kind == 'trial'";
const TRIAL_LINE: &str = "echo \"Trial run passed: signed and notarized; no release created; delete the tag (see docs/RELEASING.md)\"";
const REFETCH: &str = "fetch --force origin \"refs/tags/${TAG}:refs/tags/${TAG}\"";
const REFETCH_HEADER: &str = "git -c \"http.https://github.com/.extraheader=AUTHORIZATION: basic $(printf 'x-access-token:%s' \"$GH_TOKEN\" | base64)\" fetch --force origin \"refs/tags/${TAG}:refs/tags/${TAG}\"";
const PACKAGES: [&str; 3] = [
    "fseventsd-watchdog.pkg",
    "Uninstall-fseventsd-watchdog.pkg",
    "SHA256SUMS",
];
const SECRETS: [&str; 7] = [
    "DEVELOPER_ID_APP_P12_BASE64",
    "DEVELOPER_ID_APP_P12_PASSWORD",
    "DEVELOPER_ID_INSTALLER_P12_BASE64",
    "DEVELOPER_ID_INSTALLER_P12_PASSWORD",
    "NOTARY_KEY_P8_BASE64",
    "NOTARY_KEY_ID",
    "NOTARY_ISSUER_ID",
];

fn release() -> Yaml {
    load(&root().join(RELEASE))
}

fn release_text() -> String {
    text(&root().join(RELEASE))
}

/// A YAML value written back out as text, for "never mentions" checks.
fn dump(value: &Yaml) -> String {
    let mut out = String::new();
    YamlEmitter::new(&mut out).dump(value).expect("emit YAML");
    out
}

/// The index of the first step of `job` whose `run:` contains `needle`.
fn run_index(job: &Yaml, needle: &str) -> usize {
    steps(job)
        .iter()
        .position(|st| st["run"].as_str().is_some_and(|r| r.contains(needle)))
        .unwrap_or_else(|| panic!("no step runs {needle:?}"))
}

/// The first step of `job` whose `run:` contains `needle`.
fn step_running<'a>(job: &'a Yaml, needle: &str) -> &'a Yaml {
    &steps(job)[run_index(job, needle)]
}

/// The steps of `job` that use the action `name` (`owner/repo`).
fn steps_using<'a>(job: &'a Yaml, name: &str) -> Vec<&'a Yaml> {
    let prefix = format!("{name}@");
    steps(job)
        .iter()
        .filter(|st| st["uses"].as_str().is_some_and(|u| u.starts_with(&prefix)))
        .collect()
}

/// Every string in `value` that contains `needle`, with its key path.
fn strings_with(
    value: &Yaml,
    needle: &str,
    path: &mut Vec<String>,
    found: &mut Vec<(Vec<String>, String)>,
) {
    match value {
        Yaml::String(text) if text.contains(needle) => found.push((path.clone(), text.clone())),
        Yaml::Hash(map) => {
            for (k, v) in map {
                let key = k.as_str().map_or_else(|| format!("{k:?}"), str::to_string);
                assert!(!key.contains(needle), "a key mentions {needle}: {key}");
                path.push(key);
                strings_with(v, needle, path, found);
                path.pop();
            }
        }
        Yaml::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                path.push(i.to_string());
                strings_with(v, needle, path, found);
                path.pop();
            }
        }
        _ => {}
    }
}

fn mapping_keys(value: &Yaml) -> Vec<String> {
    value
        .as_hash()
        .unwrap_or_else(|| panic!("not a mapping: {value:?}"))
        .keys()
        .map(|k| k.as_str().expect("string key").to_string())
        .collect()
}

#[test]
fn release_triggers_only_on_version_tags() {
    let wf = release();
    assert_eq!(mapping_keys(&wf["on"]), ["push"]);
    assert_eq!(mapping_keys(&wf["on"]["push"]), ["tags"]);
    assert_eq!(wf["on"]["push"]["tags"], Yaml::Array(vec![s("v*.*.*")]));
    let permissions = wf["permissions"].as_hash().expect("permissions mapping");
    assert!(permissions.is_empty(), "top-level permissions must be {{}}");
    let names: Vec<String> = jobs(&wf).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["build", "sign", "publish"]);
}

#[test]
fn tag_kind_step_runs_first_and_gates_sign() {
    let wf = release();
    let build = &wf["jobs"]["build"];
    let first = &steps(build)[0];
    assert_eq!(first["id"], s("tag"));
    assert_eq!(first["env"]["TAG"], s("${{ github.ref_name }}"));
    for key in ["kind", "version", "tag"] {
        assert_eq!(
            build["outputs"][key],
            s(&format!("${{{{ steps.tag.outputs.{key} }}}}"))
        );
    }
    assert_eq!(wf["jobs"]["sign"]["needs"], s("build"));
    assert_eq!(wf["jobs"]["sign"]["if"], s(IF_SIGNABLE));
    assert_eq!(wf["jobs"]["publish"]["if"], s(IF_RELEASE));
}

/// What the tag-kind step does with `tag`: exit code, stderr and the
/// output file. It runs the step's `run:` text only, as the user, with
/// an empty environment and a PATH that has no programs, so the step
/// can use shell builtins only.
fn classify(tag: &str, case: usize) -> (Option<i32>, String, String) {
    support::assert_not_root();
    let run = release()["jobs"]["build"]["steps"][0]["run"]
        .as_str()
        .expect("tag step run")
        .to_string();
    let dir = std::env::temp_dir().join(format!("fsw-release-tag-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let no_programs = dir.join("empty-path");
    std::fs::create_dir_all(&no_programs).expect("scratch dir");
    let output = dir.join("github-output");
    std::fs::write(&output, "").expect("output file");
    let result = Command::new("/bin/bash")
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", &run])
        .env_clear()
        .env("PATH", &no_programs)
        .env("TAG", tag)
        .env("GITHUB_OUTPUT", &output)
        .output()
        .expect("run bash");
    let written = std::fs::read_to_string(&output).expect("read output");
    let _ = std::fs::remove_dir_all(&dir);
    (
        result.status.code(),
        String::from_utf8_lossy(&result.stderr).into_owned(),
        written,
    )
}

#[test]
fn tag_kind_step_classifies_tags() {
    let good = [
        ("v0.2.0", "release", "0.2.0"),
        ("v0.2.0-dryrun.1", "trial", "0.2.0"),
        ("v10.20.30-dryrun.12", "trial", "10.20.30"),
        ("v1.0.0", "release", "1.0.0"),
    ];
    for (case, (tag, kind, version)) in good.iter().enumerate() {
        let (code, stderr, written) = classify(tag, case);
        assert_eq!(code, Some(0), "{tag}: {stderr}");
        assert_eq!(stderr, "", "{tag}");
        assert_eq!(
            written,
            format!("kind={kind}\nversion={version}\ntag={tag}\n"),
            "{tag}"
        );
    }
    let bad = [
        "v0.2",
        "v0.2.0.1",
        "0.2.0",
        "v0.2.0-rc.1",
        "v0.2.0-dryrun.",
        "v0.2.0-dryrun.1x",
        "v0.2.0\n",
        "",
        "v0.2.0-dryrun.1\n",
        "vX.2.0",
        "v0.2.0 ",
    ];
    for (case, tag) in bad.iter().enumerate() {
        let (code, stderr, written) = classify(tag, 100 + case);
        assert_eq!(code, Some(1), "{tag:?}");
        assert_eq!(
            stderr,
            format!("fseventsd-watchdog: tag {tag}{TAG_ERROR_TAIL}"),
            "{tag:?}"
        );
        assert_eq!(written, "", "{tag:?} wrote outputs");
    }
}

#[test]
fn build_job_checks_version_main_ci_and_annotation() {
    let wf = release();
    let build = &wf["jobs"]["build"];
    let checkout = steps_using(build, "actions/checkout");
    assert_eq!(checkout.len(), 1);
    assert_eq!(checkout[0]["with"]["fetch-depth"], Yaml::Integer(0));
    let checks = step_running(build, "merge-base --is-ancestor");
    let run = checks["run"].as_str().expect("checks run");
    assert_has(
        "checks step",
        run,
        &[
            "\"$cargo_version\" != \"$VERSION\"",
            "git merge-base --is-ancestor \"$SHA\" origin/main",
            "gh api \"repos/${REPO}/actions/workflows/ci.yml/runs?event=push&branch=main&head_sha=${SHA}\"",
            "conclusion == \"success\"",
            "fseventsd-watchdog: CI on main has not passed for ${SHA}; tag only after CI on main is green, then re-run this workflow",
            REFETCH_HEADER,
            "git cat-file -t \"$TAG\"",
            "\"$(git rev-parse \"refs/tags/${TAG}^{commit}\")\" != \"$SHA\"",
        ],
    );
    let env = &checks["env"];
    assert_eq!(env["GH_TOKEN"], s("${{ github.token }}"));
    assert_eq!(env["SHA"], s("${{ github.sha }}"));
    assert_eq!(env["REPO"], s("${{ github.repository }}"));
    assert_eq!(env["TAG"], s("${{ steps.tag.outputs.tag }}"));
    assert_eq!(env["VERSION"], s("${{ steps.tag.outputs.version }}"));
    // The checks run before anything is built.
    assert!(run_index(build, "merge-base --is-ancestor") < run_index(build, "cargo build"));
}

#[test]
fn build_job_has_read_only_permissions_and_no_secrets() {
    let wf = release();
    let build = &wf["jobs"]["build"];
    assert_eq!(
        build["permissions"].as_hash().expect("permissions").len(),
        2
    );
    assert_eq!(build["permissions"]["contents"], s("read"));
    assert_eq!(build["permissions"]["actions"], s("read"));
    assert!(build["environment"].is_badvalue());
    assert!(!dump(build).contains("secrets."));
}

#[test]
fn release_build_comes_before_cargo_test() {
    let wf = release();
    let build = &wf["jobs"]["build"];
    let test = run_index(build, "cargo test --locked");
    for needle in [
        "cargo build --release --locked --target aarch64-apple-darwin",
        "cargo build --release --locked --target x86_64-apple-darwin",
        "lipo -create",
        "\"$archs\" != \"arm64 x86_64\"",
        "rustup toolchain install",
    ] {
        assert!(run_index(build, needle) < test, "{needle} after cargo test");
    }
    assert_has(
        "build job",
        &runs(build),
        &["$RUNNER_TEMP/universal/fseventsd-watchdog", "lipo -archs"],
    );
    assert_eq!(build["env"]["MACOSX_DEPLOYMENT_TARGET"], s("15.0"));
    assert_eq!(build["runs-on"], s("macos-26"));
    assert_eq!(wf["jobs"]["sign"]["runs-on"], s("macos-26"));
    assert!(run_index(build, "sw_vers") < run_index(build, "merge-base"));
    run_index(build, "xcodebuild -version");
}

#[test]
fn secrets_only_in_sign_step_env() {
    let wf = release();
    let mut found = Vec::new();
    strings_with(&wf, "secrets.", &mut Vec::new(), &mut found);
    assert_eq!(
        release_text().matches("secrets.").count(),
        found.len(),
        "secrets. appears outside YAML values (a comment?)"
    );
    let mut names = Vec::new();
    for (path, value) in &found {
        assert_eq!(path.len(), 6, "{path:?}");
        assert_eq!(
            [&path[0], &path[1], &path[2], &path[4]],
            ["jobs", "sign", "steps", "env"],
            "{path:?}"
        );
        let name = &path[5];
        assert_eq!(value, &format!("${{{{ secrets.{name} }}}}"), "{path:?}");
        names.push(name.clone());
    }
    names.sort();
    names.dedup();
    let mut expected: Vec<String> = SECRETS.iter().map(|n| n.to_string()).collect();
    expected.sort();
    assert_eq!(names, expected);
    assert!(wf["env"].is_badvalue(), "no workflow-level env");
    for (name, job) in jobs(&wf) {
        assert!(!dump(&job["env"]).contains("secrets."), "job {name} env");
    }
}

#[test]
fn release_uses_no_caches() {
    let raw = release_text();
    for needle in ["actions/cache", "Swatinem/rust-cache", "cache:"] {
        assert!(!raw.contains(needle), "release.yml mentions {needle}");
    }
}

#[test]
fn sign_never_reads_the_raw_ref() {
    let wf = release();
    let sign = &wf["jobs"]["sign"];
    assert!(!dump(sign).contains("github.ref"));
    let mut tags = 0;
    for step in steps(sign) {
        if !step["env"]["TAG"].is_badvalue() {
            tags += 1;
            assert_eq!(step["env"]["TAG"], s("${{ needs.build.outputs.tag }}"));
        }
        if !step["env"]["VERSION"].is_badvalue() {
            assert_eq!(
                step["env"]["VERSION"],
                s("${{ needs.build.outputs.version }}")
            );
        }
    }
    assert!(tags > 0, "no sign step gets TAG");
}

#[test]
fn sign_job_signs_notarizes_and_verifies() {
    let wf = release();
    let sign = &wf["jobs"]["sign"];
    assert_eq!(sign["environment"], s("release"));
    assert_eq!(sign["permissions"].as_hash().expect("permissions").len(), 1);
    assert_eq!(sign["permissions"]["contents"], s("read"));
    let run = runs(sign);
    assert_has(
        "sign job",
        &run,
        &[
            "codesign -s \"$DEVELOPER_ID_APP_NAME\" -f --timestamp -o runtime -i io.github.dsifry.fseventsd-watchdog \"$bin\"",
            "codesign --verify --strict \"$bin\"",
            "codesign -dv \"$bin\" 2>&1",
            "flags=0x10000(runtime)",
            "xcrun notarytool submit",
            "--key \"$RUNNER_TEMP/notary.p8\" --key-id \"$NOTARY_KEY_ID\" --issuer \"$NOTARY_ISSUER_ID\"",
            "--wait --output-format json",
            "!= \"Accepted\"",
            "xcrun notarytool log",
            "xcrun stapler staple",
            "pkgutil --check-signature",
            "($DEVELOPER_TEAM_ID)",
            "xcrun stapler validate",
            "spctl -a -vv -t install",
            "*accepted*",
            "*\"Notarized Developer ID\"*",
            "pkgutil --expand ",
            "lsbom -s \"$x/component.pkg/Bom\"",
            "find \"$x\" \"$y\" -name '._*'",
            "[ -e \"$y/uninstall-component.pkg/Bom\" ]",
            "[ -e \"$y/uninstall-component.pkg/Payload\" ]",
            UNINSTALL_PAYLOAD_ERROR,
            "shasum -a 256",
        ],
    );
    assert_eq!(
        build_pkg_arguments(&run),
        [
            "$VERSION",
            "$RUNNER_TEMP/unsigned/fseventsd-watchdog",
            "$RUNNER_TEMP/dist",
            "$DEVELOPER_ID_INSTALLER_NAME",
        ]
    );
    let raw = release_text();
    assert!(!raw.contains("set -x") && !raw.contains("xtrace"));
    assert!(sign["uses"].is_badvalue());
    for u in steps(sign).iter().filter_map(|st| st["uses"].as_str()) {
        assert!(
            [
                "actions/checkout@",
                "actions/download-artifact@",
                "actions/upload-artifact@"
            ]
            .iter()
            .any(|p| u.starts_with(p)),
            "sign uses {u}"
        );
    }
    let checkout = steps_using(sign, "actions/checkout");
    assert_eq!(checkout.len(), 1);
    // The step variables come from the `release` environment.
    let codesign = step_running(sign, "codesign -s");
    assert_eq!(
        codesign["env"]["DEVELOPER_ID_APP_NAME"],
        s("${{ vars.DEVELOPER_ID_APP_NAME }}")
    );
    let verify = step_running(sign, "pkgutil --check-signature");
    assert_eq!(
        verify["env"]["DEVELOPER_TEAM_ID"],
        s("${{ vars.DEVELOPER_TEAM_ID }}")
    );
    let build_pkg = step_running(sign, "scripts/build-pkg.sh");
    assert_eq!(
        build_pkg["env"]["DEVELOPER_ID_INSTALLER_NAME"],
        s("${{ vars.DEVELOPER_ID_INSTALLER_NAME }}")
    );
    // Order: sign the binary, package, notarize, verify.
    assert!(run_index(sign, "codesign -s") < run_index(sign, "scripts/build-pkg.sh"));
    assert!(run_index(sign, "scripts/build-pkg.sh") < run_index(sign, "notarytool submit"));
    assert!(run_index(sign, "notarytool submit") < run_index(sign, "stapler validate"));
}

/// Runs the sign job's first step (the identity-name check) with the
/// two variables, as the user, with an empty environment and a PATH that
/// has no programs: the step must use shell builtins only.
fn check_names(app: &str, installer: &str) -> (Option<i32>, String) {
    support::assert_not_root();
    let run = release()["jobs"]["sign"]["steps"][0]["run"]
        .as_str()
        .expect("name check run")
        .to_string();
    let dir = std::env::temp_dir().join(format!("fsw-release-names-{}", std::process::id()));
    let no_programs = dir.join("empty-path");
    std::fs::create_dir_all(&no_programs).expect("scratch dir");
    let result = Command::new("/bin/bash")
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", &run])
        .env_clear()
        .env("PATH", &no_programs)
        .env("DEVELOPER_ID_APP_NAME", app)
        .env("DEVELOPER_ID_INSTALLER_NAME", installer)
        .output()
        .expect("run bash");
    let _ = std::fs::remove_dir_all(&dir);
    (
        result.status.code(),
        String::from_utf8_lossy(&result.stderr).into_owned(),
    )
}

#[test]
fn sign_job_checks_identity_names_first_and_has_a_time_limit() {
    let wf = release();
    let sign = &wf["jobs"]["sign"];
    assert_eq!(sign["timeout-minutes"], Yaml::Integer(60));
    let first = &steps(sign)[0];
    assert_eq!(
        first["env"]["DEVELOPER_ID_APP_NAME"],
        s("${{ vars.DEVELOPER_ID_APP_NAME }}")
    );
    assert_eq!(
        first["env"]["DEVELOPER_ID_INSTALLER_NAME"],
        s("${{ vars.DEVELOPER_ID_INSTALLER_NAME }}")
    );
    assert!(first["uses"].is_badvalue(), "the check is the first step");

    let missing = |name: &str| {
        format!(
            "fseventsd-watchdog: the {name} variable is empty; set it in the release environment (see docs/RELEASING.md)\n"
        )
    };
    assert_eq!(check_names("App", "Installer"), (Some(0), String::new()));
    assert_eq!(
        check_names("", "Installer"),
        (Some(1), missing("DEVELOPER_ID_APP_NAME"))
    );
    assert_eq!(
        check_names("App", ""),
        (Some(1), missing("DEVELOPER_ID_INSTALLER_NAME"))
    );
    assert_eq!(check_names("", "").0, Some(1));
}

#[test]
fn sign_removes_the_p12_files_after_import() {
    let wf = release();
    let sign = &wf["jobs"]["sign"];
    let run = step_running(sign, "security create-keychain")["run"]
        .as_str()
        .expect("keychain run");
    let removal = "rm -f \"$RUNNER_TEMP/app.p12\" \"$RUNNER_TEMP/installer.p12\"\n";
    let removed = run.find(removal).expect("the .p12 files are removed");
    let imported = run.rfind("security import").expect("security import");
    assert!(
        imported < removed,
        "the .p12 files are removed before they are imported"
    );
    // The notary key stays until notarization.
    assert!(!run.contains("rm -f \"$RUNNER_TEMP/notary.p8\""));
}

#[test]
fn cleanup_always_deletes_keychain_and_keys() {
    let wf = release();
    let sign = &wf["jobs"]["sign"];
    let last = steps(sign).last().expect("sign steps");
    assert_eq!(last["if"], s("always()"));
    assert_has(
        "cleanup step",
        last["run"].as_str().expect("cleanup run"),
        &[
            "security delete-keychain \"$RUNNER_TEMP/signing.keychain-db\"",
            "rm -f \"$RUNNER_TEMP/app.p12\" \"$RUNNER_TEMP/installer.p12\" \"$RUNNER_TEMP/notary.p8\"",
            "security list-keychains -d user -s",
            "$RUNNER_TEMP/keychains-before",
        ],
    );
}

#[test]
fn sign_keychain_setup() {
    let wf = release();
    let sign = &wf["jobs"]["sign"];
    let step = step_running(sign, "security create-keychain");
    assert_has(
        "keychain step",
        step["run"].as_str().expect("keychain run"),
        &[
            "umask 077",
            "base64 --decode > \"$RUNNER_TEMP/app.p12\"",
            "base64 --decode > \"$RUNNER_TEMP/installer.p12\"",
            "base64 --decode > \"$RUNNER_TEMP/notary.p8\"",
            "openssl rand -hex 24",
            "-T /usr/bin/codesign -T /usr/bin/productbuild",
            "security set-key-partition-list -S apple-tool:,apple:",
            "security list-keychains -d user -s \"$RUNNER_TEMP/signing.keychain-db\"",
            "> \"$RUNNER_TEMP/keychains-before\"",
        ],
    );
}

#[test]
fn build_uploads_the_unsigned_binary() {
    let wf = release();
    let build = &wf["jobs"]["build"];
    let test = run_index(build, "cargo test --locked");
    let upload = steps(build)
        .iter()
        .position(|st| {
            st["uses"]
                .as_str()
                .is_some_and(|u| u.starts_with("actions/upload-artifact@"))
                && st["with"]["name"] == s("unsigned-binary")
        })
        .expect("an unsigned-binary upload");
    assert!(test < upload, "the binary is uploaded before the tests ran");
    assert_eq!(
        steps(build)[upload]["with"]["path"],
        s("${{ runner.temp }}/universal/fseventsd-watchdog")
    );
    let sign = &wf["jobs"]["sign"];
    let downloads = steps_using(sign, "actions/download-artifact");
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0]["with"]["name"], s("unsigned-binary"));
    assert_eq!(
        downloads[0]["with"]["path"],
        s("${{ runner.temp }}/unsigned")
    );
}

#[test]
fn trial_run_uploads_for_7_days_and_creates_no_release() {
    let wf = release();
    let sign = &wf["jobs"]["sign"];
    let uploads = steps_using(sign, "actions/upload-artifact");
    let trial: Vec<&&Yaml> = uploads
        .iter()
        .filter(|st| st["if"] == s(IF_TRIAL))
        .collect();
    assert_eq!(trial.len(), 1);
    assert_eq!(
        trial[0]["with"]["name"],
        s("fseventsd-watchdog-${{ needs.build.outputs.tag }}-signed")
    );
    assert_eq!(trial[0]["with"]["retention-days"], Yaml::Integer(7));
    let echo = step_running(sign, TRIAL_LINE);
    assert_eq!(echo["if"], s(IF_TRIAL));

    let release_upload: Vec<&&Yaml> = uploads
        .iter()
        .filter(|st| st["if"] == s(IF_RELEASE))
        .collect();
    assert_eq!(release_upload.len(), 1);
    assert_eq!(release_upload[0]["with"]["name"], s("signed"));
    let sums = step_running(sign, "> SHA256SUMS");
    assert_eq!(sums["if"], s(IF_RELEASE));
    assert_has(
        "SHA256SUMS step",
        sums["run"].as_str().expect("sums run"),
        &["shasum -a 256 fseventsd-watchdog.pkg Uninstall-fseventsd-watchdog.pkg > SHA256SUMS"],
    );

    for name in ["build", "sign"] {
        let job = &wf["jobs"][name];
        assert!(!runs(job).contains("gh release"), "{name} runs gh release");
        for step in steps(job) {
            if let Some(u) = step["uses"].as_str() {
                assert!(!u.contains("release"), "{name} uses {u}");
            }
        }
    }
}

#[test]
fn publish_makes_a_draft_from_the_annotated_tag() {
    let wf = release();
    let publish = &wf["jobs"]["publish"];
    assert_eq!(publish["needs"], Yaml::Array(vec![s("build"), s("sign")]));
    assert_eq!(
        publish["permissions"].as_hash().expect("permissions").len(),
        1
    );
    assert_eq!(publish["permissions"]["contents"], s("write"));
    assert!(publish["environment"].is_badvalue());
    assert!(!dump(publish).contains("secrets."));
    let run = runs(publish);
    assert_has(
        "publish job",
        &run,
        &[
            REFETCH,
            "git tag -l --format='%(contents)' \"$TAG\"",
            "git tag -l --format='%(contents:signature)' \"$TAG\"",
            "gh release create \"$TAG\" --draft --verify-tag --notes-file \"$RUNNER_TEMP/notes.md\" --title \"fseventsd-watchdog $VERSION\" fseventsd-watchdog.pkg Uninstall-fseventsd-watchdog.pkg SHA256SUMS",
        ],
    );
    for file in PACKAGES {
        assert!(run.contains(file));
    }
    for needle in [REFETCH, "gh release create"] {
        let step = step_running(publish, needle);
        assert_eq!(
            step["env"]["GH_TOKEN"],
            s("${{ github.token }}"),
            "{needle}"
        );
        assert_eq!(
            step["env"]["TAG"],
            s("${{ needs.build.outputs.tag }}"),
            "{needle}"
        );
    }
    let create = step_running(publish, "gh release create");
    assert_eq!(
        create["env"]["VERSION"],
        s("${{ needs.build.outputs.version }}")
    );
    let downloads = steps_using(publish, "actions/download-artifact");
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0]["with"]["name"], s("signed"));
    assert!(run_index(publish, REFETCH) < run_index(publish, "git tag -l"));
    assert!(run_index(publish, "git tag -l") < run_index(publish, "gh release create"));
}

/// The notes are the tag message, verbatim, without a signed tag's
/// PGP/SSH signature: `%(contents)` is the message followed by the
/// signature, and `%(contents:signature)` is that signature, so the step
/// cuts the one off the end of the other (CodeRabbit PR #5). Field names
/// per https://git-scm.com/docs/git-for-each-ref. Not
/// `%(contents:subject)`: it joins the lines of the first paragraph, so
/// `# 0.2.0` followed by a list would become one line.
const NOTES_LINES: &str = "notes=$(git tag -l --format='%(contents)' \"$TAG\")\n\
signature=$(git tag -l --format='%(contents:signature)' \"$TAG\")\n\
printf '%s\\n' \"${notes%\"$signature\"}\" > \"$RUNNER_TEMP/notes.md\"\n";

fn notes_run() -> String {
    step_running(&release()["jobs"]["publish"], "git tag -l")["run"]
        .as_str()
        .expect("notes step run")
        .to_string()
}

/// Runs the whole notes step with the real `git` in a scratch repository
/// whose tag `v0.2.0` has the raw message `message` (signature included,
/// made with `git mktag`, which does not verify signatures). Returns the
/// exit code, stderr and the notes file.
fn notes_for_tag(message: &str, case: usize) -> (Option<i32>, String, String) {
    support::assert_not_root();
    let dir = std::env::temp_dir().join(format!("fsw-tag-notes-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let git = |args: &[&str], input: Option<&str>| -> String {
        let mut cmd = Command::new("/usr/bin/git");
        cmd.args(args)
            .current_dir(&dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = cmd.spawn().expect("git");
        let mut stdin = child.stdin.take().expect("stdin");
        if let Some(text) = input {
            std::io::Write::write_all(&mut stdin, text.as_bytes()).expect("git stdin");
        }
        drop(stdin);
        let out = child.wait_with_output().expect("git");
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8(out.stdout)
            .expect("utf8")
            .trim()
            .to_string()
    };
    git(&["init", "-q"], None);
    git(&["commit", "-q", "--allow-empty", "-m", "c"], None);
    let commit = git(&["rev-parse", "HEAD"], None);
    let object = format!(
        "object {commit}\ntype commit\ntag v0.2.0\ntagger t <t@example.com> 0 +0000\n\n{message}"
    );
    let tag = git(&["mktag"], Some(&object));
    git(&["update-ref", "refs/tags/v0.2.0", &tag], None);
    let result = Command::new("/bin/bash")
        .args([
            "--noprofile",
            "--norc",
            "-eo",
            "pipefail",
            "-c",
            &notes_run(),
        ])
        .current_dir(&dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("TAG", "v0.2.0")
        .env("RUNNER_TEMP", &dir)
        .output()
        .expect("run bash");
    let notes = std::fs::read_to_string(dir.join("notes.md")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    (
        result.status.code(),
        String::from_utf8_lossy(&result.stderr).into_owned(),
        notes,
    )
}

const PGP: &str = "-----BEGIN PGP SIGNATURE-----\n\niQEz\n-----END PGP SIGNATURE-----\n";
const SSH: &str = "-----BEGIN SSH SIGNATURE-----\nU1NI\n-----END SSH SIGNATURE-----\n";

#[test]
fn notes_exclude_the_tag_signature() {
    let run = notes_run();
    assert!(run.starts_with(NOTES_LINES), "{run}");
    assert!(!run.contains("contents:subject"), "{run}");
    assert!(!run.contains("contents:body"), "{run}");
    let notes = "# fseventsd-watchdog 0.2.0\n- one\n- two\n\n## Fixes\n\n- three\n";
    for (case, signature) in ["", PGP, SSH].iter().enumerate() {
        // A signed tag's notes may end in one extra newline; Markdown
        // ignores trailing blank lines.
        let (code, stderr, got) = notes_for_tag(&format!("{notes}{signature}"), case);
        assert_eq!((code, stderr), (Some(0), String::new()), "{signature:?}");
        assert_eq!(got.trim_end(), notes.trim_end(), "{signature:?}");
    }
    let empty = "fseventsd-watchdog: tag v0.2.0 has an empty message; it is the release notes\n";
    for (case, signature) in [PGP, SSH].iter().enumerate() {
        let (code, stderr, _) = notes_for_tag(signature, 10 + case);
        assert_eq!(
            (code, stderr),
            (Some(1), empty.to_string()),
            "{signature:?}"
        );
    }
}

/// Runs the notes step's check (every line after the lines that write
/// the file) on a notes file holding `notes`, as the user, with
/// an empty environment and a PATH holding only `grep`.
fn check_notes(notes: &str, case: usize) -> (Option<i32>, String) {
    support::assert_not_root();
    let run = step_running(&release()["jobs"]["publish"], "git tag -l")["run"]
        .as_str()
        .expect("notes step run")
        .to_string();
    let at = run.find("\nif ").expect("notes step has a check") + 1;
    let (first, check) = run.split_at(at);
    assert_eq!(first, NOTES_LINES);
    let dir = std::env::temp_dir().join(format!("fsw-release-notes-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("path");
    std::fs::create_dir_all(&path).expect("scratch dir");
    std::os::unix::fs::symlink("/usr/bin/grep", path.join("grep")).expect("grep link");
    std::fs::write(dir.join("notes.md"), notes).expect("notes file");
    let result = Command::new("/bin/bash")
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c", check])
        .env_clear()
        .env("PATH", &path)
        .env("TAG", "v0.2.0")
        .env("RUNNER_TEMP", &dir)
        .output()
        .expect("run bash");
    let _ = std::fs::remove_dir_all(&dir);
    (
        result.status.code(),
        String::from_utf8_lossy(&result.stderr).into_owned(),
    )
}

/// `git tag -l --format='%(contents)'` prints a newline even for an
/// empty annotated-tag message, so a blank notes file must fail too
/// (Bugbot PR #5).
#[test]
fn notes_step_rejects_blank_messages() {
    let empty = "fseventsd-watchdog: tag v0.2.0 has an empty message; it is the release notes\n";
    for (case, notes) in ["", "\n", " \n\t\n"].iter().enumerate() {
        assert_eq!(
            check_notes(notes, case),
            (Some(1), empty.to_string()),
            "{notes:?}"
        );
    }
    for (case, notes) in ["Notes\n", "\n- fix\n"].iter().enumerate() {
        assert_eq!(
            check_notes(notes, 10 + case),
            (Some(0), String::new()),
            "{notes:?}"
        );
    }
}

// ---- docs/RELEASING.md (spec §6 RELEASING list, DC10, decision 14 A) ----

const RELEASING: &str = "docs/RELEASING.md";

fn releasing_text() -> String {
    text(&root().join(RELEASING))
}

#[test]
fn releasing_doc_covers_required_items() {
    let doc = releasing_text();
    // Certificates, the notary key, secrets and variables.
    assert_has(
        "RELEASING.md (keys)",
        &doc,
        &[
            "Developer ID Application",
            "Developer ID Installer",
            ".p12",
            "Developer role",
            "App Store Connect",
            "DEVELOPER_ID_APP_P12_BASE64",
            "DEVELOPER_ID_APP_P12_PASSWORD",
            "DEVELOPER_ID_INSTALLER_P12_BASE64",
            "DEVELOPER_ID_INSTALLER_P12_PASSWORD",
            "NOTARY_KEY_P8_BASE64",
            "NOTARY_KEY_ID",
            "NOTARY_ISSUER_ID",
            "DEVELOPER_ID_APP_NAME",
            "DEVELOPER_ID_INSTALLER_NAME",
            "DEVELOPER_TEAM_ID",
        ],
    );
    // The installer panes link to the project page, so it must be live first.
    assert_has(
        "RELEASING.md (page first)",
        &doc,
        &["the project page is live"],
    );
    // The environment and repository settings.
    assert_has(
        "RELEASING.md (settings)",
        &doc,
        &[
            "required reviewer",
            "v*.*.*",
            "commit SHA",
            "immutable releases",
            "ruleset",
            "force-push",
            "fork",
            "must be public",
            "GitHub Enterprise",
            "required status checks",
            "`coverage`",
            "`package`",
        ],
    );
    // The trial run (DC10): verify only.
    assert_has(
        "RELEASING.md (trial run)",
        &doc,
        &[
            "-dryrun.1",
            "git push --delete origin v",
            "git tag -d v",
            "Team is not yet configured for notarization",
            "do not install the trial package",
            "pkgutil --check-signature",
            "spctl -a -vv -t install",
            "xcrun stapler validate",
            "cancel",
        ],
    );
    // Releasing, redoing, withdrawing, and key lifetimes.
    assert_has(
        "RELEASING.md (releasing)",
        &doc,
        &[
            "git tag -a",
            "draft",
            "delete the draft",
            "bump the patch version",
            "cannot be reused",
            "Background Items Added",
            "Login Items",
            "--check",
            "withdraw",
            "expire",
            "rotate",
            "revoke",
        ],
    );
    // Apple and GitHub facts (fix round 1): G2 intermediary, yearly
    // renewal, revocation by email, exact settings labels.
    assert_has(
        "RELEASING.md (Apple and GitHub facts)",
        &doc,
        &[
            "2027-02-01",
            "openssl x509 -noout -issuer",
            "one year",
            "re-signed",
            "calendar reminder",
            "product-security@apple.com",
            "can no longer be installed",
            "Enable release immutability",
            "cannot be moved or reused",
            "Apple Developer Programs Support",
            "gh run view",
            "--json headSha",
            "Approve and deploy",
            "Always",
            "security find-certificate -a",
            "the universal binary has architectures",
            "no longer points at",
            "has an empty message",
            "AppleDouble ._ entries",
        ],
    );
    // The G2 check in Keychain Access (final review): the Issued by line
    // shows only the common name, the same for both intermediaries.
    // Compared with line breaks and indents collapsed to single spaces.
    let flat = doc.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_has(
        "RELEASING.md (G2 in Keychain Access)",
        &flat,
        &[
            "the **Issued by** line shows only the common name, which is the same for both intermediaries",
            "expand **Issuer Name**, and read **Organizational Unit**: `G2` is current; `Apple Certification Authority` is the old intermediary, so replace the certificate",
            "Do not read it from the **Developer ID Certification Authority** entry itself",
            "A step near the end prints \"Trial run passed:",
            // 3.6: Intel runs everywhere but is not a required check.
            "required status checks (the job names from `ci.yml`; each appears after it has run once): `test (macos-latest)`, `test (macos-15)`, `coverage` and `package`.",
            "`test (macos-15-intel)` still runs on every pull request and push to `main`, but is not a required check: Intel runners are scarce",
            "A release still needs the whole `ci.yml` run on `main` to pass, Intel included, because `release.yml` checks the run's conclusion.",
            // 2.2 as Apple shows it on 2026-12-13: G2 with no choice, no
            // CSR reuse, and the Keychain Access workaround.
            "Certificates are issued from the Developer ID G2 intermediary certificate authority (Sub-CA)",
            "there is nothing to choose",
            "The uploaded CSR file has already been used to generate another certificate",
            "make a new request file for each certificate",
            "The specified item could not be found in the keychain",
            "select **login** → **My Certificates**",
            "click an empty area of the list so that nothing is selected",
            "older intermediary, which expires on 2027-02-01",
        ],
    );
    for stale in [
        "choose **G2 Sub-CA",
        "choose G2 Sub-CA",
        "Developer ID Certificate Intermediary, choose",
        "five years",
        "stay valid after the certificate expires",
        "shows the same.",
        "or similar",
        "Its last step prints",
    ] {
        assert!(!flat.contains(stale), "RELEASING.md still says {stale:?}");
    }
    // The page placeholders only (decision F1): no real Team ID shapes
    // other than the spec's documented example.
    for line in doc.lines() {
        assert!(
            !(line.contains("Developer ID Application: ")
                || line.contains("Developer ID Installer: "))
                || line.contains("PLACEHOLDER"),
            "identity example without placeholders: {line}"
        );
    }
}

/// `git tag -a` strips `#` lines from the message by default
/// (`--cleanup=strip`), which would drop the Markdown headings of the
/// release notes; `--cleanup=whitespace` keeps them (CodeRabbit PR #5).
#[test]
fn releasing_tags_keep_markdown_headings() {
    let doc = releasing_text();
    let uses = doc.matches("git tag -a").count();
    assert!(uses >= 2, "RELEASING.md shows git tag -a {uses} times");
    assert_eq!(
        doc.matches("git tag -a --cleanup=whitespace").count(),
        uses,
        "every git tag -a in RELEASING.md needs --cleanup=whitespace"
    );
}

#[test]
fn releasing_prose_lines_are_wrapped() {
    let mut in_fence = false;
    for (i, line) in releasing_text().lines().enumerate() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        // Code blocks, table rows and a line that is one code span
        // (a command) cannot be wrapped.
        let trimmed = line.trim();
        if in_fence
            || line.starts_with('|')
            || (trimmed.len() > 1 && trimmed.starts_with('`') && trimmed.ends_with('`'))
        {
            continue;
        }
        assert!(
            line.chars().count() <= 80,
            "RELEASING.md line {} is longer than 80 characters: {line}",
            i + 1
        );
    }
}

/// Every `cd` in a command block runs in a subshell, so the reader's
/// shell stays in the repository clone for the `git` and `gh` commands
/// that follow (CodeRabbit PR #5).
#[test]
fn releasing_commands_never_leave_the_clone() {
    let doc = releasing_text();
    let mut in_fence = false;
    for (i, line) in doc.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            assert!(
                !line.trim_start().starts_with("cd "),
                "RELEASING.md line {}: a bare cd leaves the clone: {line}",
                i + 1
            );
        }
    }
    assert_has(
        "RELEASING.md (subshells)",
        &doc,
        &["(cd ~/fsw-trial &&", "(cd ~/fsw-0.2.0 &&"],
    );
}

/// `PAGES_ENABLED` and the page go live before the first release is
/// published (part 7 waits for the page; CodeRabbit PR #5).
#[test]
fn releasing_puts_the_page_before_publishing() {
    let doc = releasing_text();
    assert!(
        !doc.contains("Leave it unset until the first release is published"),
        "RELEASING.md still delays PAGES_ENABLED until after publishing"
    );
    let flat = doc.split_whitespace().collect::<Vec<_>>().join(" ");
    let variable = flat
        .find("(`PAGES_ENABLED` is a separate repository variable")
        .expect("the PAGES_ENABLED note");
    let publishing = flat.find("## 7. Publishing").expect("part 7");
    let note = &flat[variable..publishing];
    assert_has(
        "RELEASING.md (PAGES_ENABLED note)",
        note,
        &[
            "`.github/workflows/pages.yml`",
            "project-page pull request",
            "before you publish the first release",
            "part 7 waits for it",
        ],
    );
}

#[test]
fn h3_checklist_is_ordered() {
    let doc = releasing_text();
    let order = [
        "upgrade over the old-path source install",
        "reinstall the same version",
        "uninstall package",
        "fresh install",
        "sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall",
        "install again",
        "approval step",
        "delete the draft",
    ];
    let mut from = 0;
    for needle in order {
        let at = doc[from..]
            .find(needle)
            .unwrap_or_else(|| panic!("RELEASING.md lacks {needle:?} after byte {from}"));
        from += at + needle.len();
    }
}

/// The project page (§8): deployable by hand, and on a push to main that
/// touches `site/` only once the repository variable `PAGES_ENABLED` is
/// `true` (note N4).
#[test]
fn pages_workflow_is_dispatch_or_gated() {
    let wf = load(&root().join(PAGES));
    assert_eq!(mapping_keys(&wf["on"]), ["workflow_dispatch", "push"]);
    assert_eq!(mapping_keys(&wf["on"]["push"]), ["branches", "paths"]);
    assert_eq!(wf["on"]["push"]["branches"], Yaml::Array(vec![s("main")]));
    assert_eq!(wf["on"]["push"]["paths"], Yaml::Array(vec![s("site/**")]));
    assert_eq!(wf["permissions"].as_hash().expect("mapping").len(), 0);

    let all = jobs(&wf);
    assert_eq!(all.len(), 1);
    let (name, job) = &all[0];
    assert_eq!(name, "deploy");
    assert_eq!(
        job["if"],
        s("github.event_name == 'workflow_dispatch' || vars.PAGES_ENABLED == 'true'")
    );
    assert_eq!(
        mapping_keys(&job["permissions"]),
        ["pages", "id-token", "contents"]
    );
    assert_eq!(job["permissions"]["pages"], s("write"));
    assert_eq!(job["permissions"]["id-token"], s("write"));
    assert_eq!(job["permissions"]["contents"], s("read"));
    assert_eq!(job["environment"], s("github-pages"));

    let used: Vec<&str> = steps(job)
        .iter()
        .map(|st| st["uses"].as_str().expect("every step is an action"))
        .collect();
    assert_eq!(used.len(), 3);
    assert!(used[0].starts_with("actions/checkout@"));
    assert!(used[1].starts_with("actions/upload-pages-artifact@"));
    assert!(used[2].starts_with("actions/deploy-pages@"));
    assert_eq!(
        steps(job)[0]["with"]["persist-credentials"],
        Yaml::Boolean(false)
    );
    assert_eq!(steps(job)[1]["with"]["path"], s("site"));
}
