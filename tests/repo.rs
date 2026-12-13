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

/// The keys of one `[table]` in a TOML file, in order. Enough for the
/// flat tables these tests read (no inline tables spanning lines).
fn table_keys(text: &str, table: &str) -> Vec<String> {
    let header = format!("[{table}]");
    let mut inside = false;
    let mut keys = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == header;
            continue;
        }
        if inside && !line.is_empty() && !line.starts_with('#') {
            let key = line.split('=').next().unwrap_or_default().trim();
            keys.push(key.to_string());
        }
    }
    keys
}

#[test]
fn shipped_dependencies_are_libc_only() {
    let toml = std::fs::read_to_string(root().join("Cargo.toml")).expect("Cargo.toml exists");
    assert_eq!(table_keys(&toml, "dependencies"), ["libc"]);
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
