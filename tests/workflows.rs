//! Checks on the GitHub Actions workflows. They cannot run locally, so
//! these tests parse the YAML and pin its security-relevant shape:
//! pinned actions, explicit permissions, no `${{ }}` inside `run:`,
//! checkouts without stored credentials, and the CI jobs (§7).

use std::path::{Path, PathBuf};

use yaml_rust2::{Yaml, YamlLoader};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

const CI: &str = ".github/workflows/ci.yml";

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
            "cargo test --locked",
        ],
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

#[test]
fn ci_requires_shellcheck() {
    let ci = ci();
    let test = &ci["jobs"]["test"];
    assert_eq!(test["env"]["FSW_REQUIRE_SHELLCHECK"], s("1"));
    let runs: Vec<&str> = steps(test)
        .iter()
        .filter_map(|st| st["run"].as_str())
        .collect();
    let install = runs
        .iter()
        .position(|r| r.trim() == "brew install shellcheck")
        .expect("a `brew install shellcheck` step");
    let cargo_test = runs
        .iter()
        .position(|r| r.contains("cargo test --locked"))
        .expect("a cargo test step");
    assert!(
        install < cargo_test,
        "shellcheck is installed after the tests"
    );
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

/// The arguments of the `scripts/build-pkg.sh` call in `text`, split on
/// whitespace with double-quoted words kept whole.
fn build_pkg_arguments(text: &str) -> Vec<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("scripts/build-pkg.sh "))
        .expect("a scripts/build-pkg.sh call");
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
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
            "test ! -e",
            "uninstall-component.pkg/Bom",
            "uninstall-component.pkg/Payload",
            "fseventsd-watchdog: the package contains AppleDouble ._ entries",
            "cargo test --locked --test pkg_build",
        ],
    );
}
