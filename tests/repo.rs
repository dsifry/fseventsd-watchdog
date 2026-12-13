//! Repository-level checks: licence text and Cargo metadata.

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn license_is_the_gpl3_text() {
    let text = std::fs::read_to_string(root().join("LICENSE")).expect("LICENSE exists");
    assert!(text.contains("GNU GENERAL PUBLIC LICENSE"));
    assert!(text.contains("Version 3, 29 June 2007"));
    assert!(text.contains("END OF TERMS AND CONDITIONS"));
    assert_eq!(text.lines().count(), 674);
}

#[test]
fn cargo_metadata_names_licence_and_repository() {
    let toml = std::fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml exists");
    assert!(toml.lines().any(|l| l == "license = \"GPL-3.0-or-later\""));
    assert!(
        toml.lines()
            .any(|l| l == "repository = \"https://github.com/dsifry/fseventsd-watchdog\"")
    );
}

/// The dotted-key segments of a TOML table header such as
/// `target.'cfg(unix)'.dependencies`, with quotes removed. Dots inside
/// quotes do not split.
fn header_segments(header: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut segment = String::new();
    let mut quote: Option<char> = None;
    for c in header.chars() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '.') => segments.push(std::mem::take(&mut segment).trim().to_string()),
            (_, c) => segment.push(c),
        }
    }
    segments.push(segment.trim().to_string());
    segments
}

/// The names of the normal (shipped) dependencies in a Cargo manifest:
/// `[dependencies]`, `[dependencies.NAME]`, `[target.T.dependencies]` and
/// `[target.T.dependencies.NAME]`. Dev- and build-dependencies are not
/// shipped in the binary and are left out.
fn shipped_dependencies(manifest: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut inside = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            let header = line.trim_start_matches('[').trim_end_matches(']');
            let segments = header_segments(header);
            let rest = match segments.first().map(String::as_str) {
                Some("dependencies") => &segments[1..],
                Some("target") if segments.get(2).is_some_and(|s| s == "dependencies") => {
                    &segments[3..]
                }
                _ => {
                    inside = false;
                    continue;
                }
            };
            inside = rest.is_empty();
            if let Some(name) = rest.first() {
                names.push(name.clone());
            }
            continue;
        }
        if inside && !line.is_empty() && !line.starts_with('#') {
            let key = line.split(['=', '.']).next().unwrap_or_default().trim();
            names.push(key.trim_matches('"').to_string());
        }
    }
    names
}

#[test]
fn shipped_dependencies_reads_every_normal_dependency_table() {
    let manifest = r#"
[dependencies]
libc = "0.2"
serde.version = "1"

[dependencies.log]
version = "0.4"

[target.'cfg(target_os = "macos")'.dependencies]
core-foundation = "0.10"

[target."x86_64-apple-darwin".dependencies.rand]
version = "0.9"

[dev-dependencies]
yaml-rust2 = "0.13"

[target.'cfg(unix)'.dev-dependencies]
tempfile = "3"

[build-dependencies]
cc = "1"
"#;
    assert_eq!(
        shipped_dependencies(manifest),
        ["libc", "serde", "log", "core-foundation", "rand"]
    );
}

#[test]
fn shipped_dependencies_are_libc_only() {
    let toml = std::fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml exists");
    assert_eq!(shipped_dependencies(&toml), ["libc"]);
}

#[test]
fn toolchain_file_pins_version_components_targets() {
    let text = std::fs::read_to_string(root().join("rust-toolchain.toml"))
        .expect("rust-toolchain.toml exists");
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    assert_eq!(
        lines,
        [
            "[toolchain]",
            "channel = \"1.100.1\"",
            "components = [\"rustfmt\", \"clippy\", \"llvm-tools-preview\"]",
            "targets = [\"aarch64-apple-darwin\", \"x86_64-apple-darwin\"]",
            "profile = \"minimal\"",
        ]
    );
}
