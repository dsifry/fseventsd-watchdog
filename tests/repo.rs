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
