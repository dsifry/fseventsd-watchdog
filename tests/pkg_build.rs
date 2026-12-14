//! Checks of the installer panes, the Distribution templates and the
//! packages `scripts/build-pkg.sh` builds.
//!
//! The pane and template checks only read files. The build checks run
//! `build-pkg.sh` as the user, without a signing identity, into a
//! per-test folder under the temp dir, and inspect the result with
//! `pkgutil --expand`/`--expand-full` and `lsbom`. Nothing here installs
//! or opens a package, or runs a packaged script (S1, S2).

#![cfg(target_os = "macos")]

mod support;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PAGE: &str = "https://dsifry.github.io/fseventsd-watchdog/";

fn read(relative: &str) -> String {
    fs::read_to_string(support::repo_path(relative)).unwrap_or_else(|e| panic!("{relative}: {e}"))
}

/// A pane as the reader sees it: the few HTML entities the panes use are decoded.
fn pane(relative: &str) -> String {
    read(relative)
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

fn assert_has(name: &str, text: &str, needles: &[&str]) {
    for needle in needles {
        assert!(text.contains(needle), "{name} lacks {needle:?}");
    }
}

const PANES: &[&str] = &[
    "pkg/resources/welcome.html",
    "pkg/resources/readme.html",
    "pkg/resources/conclusion.html",
    "pkg/uninstall-resources/welcome.html",
    "pkg/uninstall-resources/conclusion.html",
];

#[test]
fn install_welcome_pane_covers_spec() {
    let text = pane("pkg/resources/welcome.html");
    assert_has(
        "install welcome",
        &text,
        &[
            "/Library/PrivilegedHelperTools/fseventsd-watchdog",
            "/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall",
            "/Library/LaunchDaemons/local.fseventsd-watchdog.plist",
            "runs as root",
            "Background Items Added",
            "upgrade",
            "If Installer says the installation failed",
            "Login Items & Extensions",
            "Window > Installer Log",
            "Show All Logs",
            "fseventsd-watchdog:",
            PAGE,
            "runs as root (with full administrator access)",
            "search box of the log window",
            "If the failure came after the old copy was stopped, the watchdog stays stopped until you run the installer again",
        ],
    );
    assert!(!text.contains("Until you do"));
}

#[test]
fn install_readme_pane_is_not_a_licence() {
    let text = pane("pkg/resources/readme.html");
    assert_has(
        "install readme",
        &text,
        &[
            "Free software under the GNU GPL v3 or later",
            "https://github.com/dsifry/fseventsd-watchdog",
            PAGE,
        ],
    );
    for template in ["pkg/distribution.xml", "pkg/uninstall-distribution.xml"] {
        assert!(
            !read(template).contains("<license"),
            "{template} has a licence pane"
        );
    }
}

#[test]
fn install_conclusion_pane_covers_spec() {
    let text = pane("pkg/resources/conclusion.html");
    assert_has(
        "install conclusion",
        &text,
        &[
            "Activity Monitor",
            "All Processes",
            "fseventsd-watchdog",
            "Terminal",
            "not shown",
            "sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check",
            "OK",
            "Uninstall-fseventsd-watchdog.pkg",
            "(from the same release page)",
            "sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall",
            "#check",
        ],
    );
    assert!(!text.contains("same download"), "stale wording");
}

#[test]
fn uninstall_panes_cover_spec() {
    let welcome = pane("pkg/uninstall-resources/welcome.html");
    assert_has(
        "uninstall welcome",
        &welcome,
        &[
            "Installer calls this an installation",
            "Show All Logs",
            "fseventsd-watchdog:",
            "open the uninstaller again",
            PAGE,
        ],
    );
    let conclusion = pane("pkg/uninstall-resources/conclusion.html");
    assert_has(
        "uninstall conclusion",
        &conclusion,
        &[
            "/var/log/fseventsd-watchdog.log",
            "/var/run/fseventsd-watchdog",
            "Login Items",
            "receipt",
            "started the watchdog by hand",
            "a second copy",
            "the background service is stopped",
        ],
    );
}

/// Apple's Distribution XML Reference allows `allowed-os-versions` only
/// inside `volume-check` (CodeRabbit PR #5). The block is the form
/// `productbuild --synthesize` emits for a 15.0 minimum: a plain
/// `<volume-check>` with no `script` attribute (Bugbot PR #5). `text`
/// must hold exactly one such block, with the `os-version` minimum
/// inside it, and no `allowed-os-versions` anywhere else.
fn assert_os_check_in_volume_check(name: &str, text: &str) {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let block = "<volume-check> <allowed-os-versions> \
                 <os-version min=\"15.0\"/> </allowed-os-versions> </volume-check>";
    assert_eq!(
        flat.matches(block).count(),
        1,
        "{name}: no volume-check block holding the OS check:\n{text}"
    );
    assert_eq!(
        flat.matches("<allowed-os-versions>").count(),
        1,
        "{name}: allowed-os-versions outside volume-check"
    );
    assert_eq!(
        flat.matches("<volume-check").count(),
        1,
        "{name}: one volume-check"
    );
    assert!(
        !flat.contains("script=\"true\"") && !flat.contains("<volume-check script"),
        "{name}: volume-check carries a script attribute"
    );
}

#[test]
fn distribution_templates_pin_os_arch_domains_panes_titles() {
    let install = read("pkg/distribution.xml");
    let uninstall = read("pkg/uninstall-distribution.xml");
    let common = [
        "<domains enable_localSystem=\"true\" enable_anywhere=\"false\" enable_currentUserHome=\"false\"/>",
        "<os-version min=\"15.0\"/>",
        "hostArchitectures=\"arm64,x86_64\"",
        "customize=\"never\"",
        "require-scripts=\"false\"",
        "<welcome file=\"welcome.html\" mime-type=\"text/html\"/>",
        "<conclusion file=\"conclusion.html\" mime-type=\"text/html\"/>",
    ];
    assert_has("install template", &install, &common);
    assert_has("uninstall template", &uninstall, &common);
    assert_os_check_in_volume_check("install template", &install);
    assert_os_check_in_volume_check("uninstall template", &uninstall);

    assert_has(
        "install template",
        &install,
        &[
            "<title>fseventsd-watchdog @VERSION@</title>",
            "<readme file=\"readme.html\" mime-type=\"text/html\"/>",
            "<pkg-ref id=\"io.github.dsifry.fseventsd-watchdog\" version=\"@VERSION@\">#component.pkg</pkg-ref>",
            "<pkg-ref id=\"io.github.dsifry.fseventsd-watchdog\"/>",
        ],
    );
    assert_eq!(
        install.matches("@VERSION@").count(),
        2,
        "title and pkg-ref version"
    );
    assert_eq!(
        install.match_indices("<title>").count(),
        1,
        "one title in the install template"
    );
    assert!(!install.contains("uninstall-component"));

    assert_has(
        "uninstall template",
        &uninstall,
        &[
            "<title>Uninstall fseventsd-watchdog</title>",
            "<pkg-ref id=\"io.github.dsifry.fseventsd-watchdog.uninstall\"",
            "#uninstall-component.pkg</pkg-ref>",
        ],
    );
    assert!(!uninstall.contains("<readme"));
    assert!(!uninstall.contains("@VERSION@"));
}

#[test]
fn panes_are_plain_html() {
    for path in PANES {
        let text = read(path);
        assert!(
            !text.to_lowercase().contains("<script"),
            "{path} has a script"
        );
        assert!(!text.contains("http://"), "{path} has an http:// link");
        assert!(!text.contains("PLACEHOLDER"), "{path} has a placeholder");
    }
}

#[test]
fn panes_have_no_placeholders() {
    for dir in ["pkg/resources", "pkg/uninstall-resources"] {
        for entry in fs::read_dir(support::repo_path(dir)).expect("pane directory") {
            let path = entry.expect("entry").path();
            let text = fs::read_to_string(&path).expect("pane text");
            assert!(
                !text.contains("PLACEHOLDER"),
                "{} has a placeholder",
                path.display()
            );
        }
    }
}

// ---------------------------------------------------------------------
// scripts/build-pkg.sh and the packages it builds
// ---------------------------------------------------------------------

const BUILD_PKG: &str = "scripts/build-pkg.sh";
const ASSEMBLE: &str = "scripts/assemble.sh";
const COMMON: &str = "pkg/lib/common.sh";
const VERSION: &str = "9.8.7";
const INSTALL_PKG: &str = "fseventsd-watchdog.pkg";
const UNINSTALL_PKG: &str = "Uninstall-fseventsd-watchdog.pkg";
const PKG_ID: &str = "io.github.dsifry.fseventsd-watchdog";
const HELPER_IN_PAYLOAD: &str = "Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall";
const BINARY_IN_PAYLOAD: &str = "Library/PrivilegedHelperTools/fseventsd-watchdog";
const PLIST_IN_PAYLOAD: &str = "Library/LaunchDaemons/local.fseventsd-watchdog.plist";

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_fseventsd-watchdog")
}

/// A per-test folder under the temp dir, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fsw-pkg-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        Scratch(dir.canonicalize().expect("canonical scratch dir"))
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs `build-pkg.sh` with `args`, as the user, from the repository
/// root, with no signing identity.
fn run_build(args: &[&OsStr]) -> Output {
    support::assert_not_root();
    Command::new(support::repo_path(BUILD_PKG))
        .args(args)
        .current_dir(support::repo_path(""))
        .env_clear()
        .output()
        .expect("run build-pkg.sh")
}

fn checked(what: &str, out: Output) -> Output {
    assert!(
        out.status.success(),
        "{what} failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn tool(program: &str, args: &[&OsStr]) -> Output {
    support::assert_not_root();
    let out = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("run {program}: {e}"));
    checked(program, out)
}

/// Both packages, built unsigned and expanded: `x` is the install
/// package expanded, `y` the uninstall package expanded, `f` the install
/// package fully expanded (payload unpacked).
struct Built {
    scratch: Scratch,
}

impl Built {
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(name);
        let out_dir = scratch.path("out");
        checked(
            "build-pkg.sh",
            run_build(&[VERSION.as_ref(), binary().as_ref(), out_dir.as_os_str()]),
        );
        tool(
            "/usr/sbin/pkgutil",
            &[
                "--expand".as_ref(),
                out_dir.join(INSTALL_PKG).as_os_str(),
                scratch.path("x").as_os_str(),
            ],
        );
        tool(
            "/usr/sbin/pkgutil",
            &[
                "--expand".as_ref(),
                out_dir.join(UNINSTALL_PKG).as_os_str(),
                scratch.path("y").as_os_str(),
            ],
        );
        tool(
            "/usr/sbin/pkgutil",
            &[
                "--expand-full".as_ref(),
                out_dir.join(INSTALL_PKG).as_os_str(),
                scratch.path("f").as_os_str(),
            ],
        );
        Built { scratch }
    }

    fn x(&self, relative: &str) -> PathBuf {
        self.scratch.path("x").join(relative)
    }

    fn y(&self, relative: &str) -> PathBuf {
        self.scratch.path("y").join(relative)
    }

    fn f(&self, relative: &str) -> PathBuf {
        self.scratch.path("f").join(relative)
    }

    /// `lsbom -p fmug` of the install component, without the local
    /// AppleDouble `._` entries.
    fn bom(&self) -> Vec<String> {
        let out = tool(
            "/usr/bin/lsbom",
            &[
                "-p".as_ref(),
                "fmug".as_ref(),
                self.x("component.pkg/Bom").as_os_str(),
            ],
        );
        String::from_utf8(out.stdout)
            .expect("utf-8 lsbom")
            .lines()
            .filter(|line| {
                let path = line.split('\t').next().unwrap_or("");
                !last_component(path).starts_with("._")
            })
            .map(str::to_owned)
            .collect()
    }
}

fn last_component(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Every file and folder under `dir`, relative to it and sorted, without
/// the local AppleDouble `._` entries.
fn listing(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("entry").path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if name.starts_with("._") {
                continue;
            }
            let relative = path
                .strip_prefix(base)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            found.push(relative);
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                walk(base, &path, found);
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

fn text_of(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn bytes_of(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .permissions()
        .mode()
        & 0o7777
}

/// What `assemble.sh TEMPLATE OUTPUT LAST` writes, built into `scratch`.
fn assembled(scratch: &Scratch, template: &str, last: &str) -> String {
    let output = scratch.path("assembled");
    support::assert_not_root();
    let out = Command::new(support::repo_path(ASSEMBLE))
        .arg(support::repo_path(template))
        .arg(&output)
        .arg(last)
        .env_clear()
        .output()
        .expect("run assemble.sh");
    checked("assemble.sh", out);
    let text = text_of(&output);
    let _ = fs::remove_file(&output);
    text
}

/// True if a code line runs `source` or `.`.
fn sources_something(text: &str) -> bool {
    text.lines().any(|line| {
        let code = support::code_of(line);
        let first = code.split_whitespace().next().unwrap_or("");
        first == "source" || first == "."
    })
}

/// The value of `name="..."` in the `<pkg-info` tag of a `PackageInfo`.
fn attribute(text: &str, name: &str) -> String {
    let tag_start = text.find("<pkg-info ").expect("a <pkg-info tag");
    let tag = &text[tag_start..];
    let tag = &tag[..tag.find('>').expect("the tag ends")];
    let key = format!(" {name}=\"");
    let start = tag.find(&key).unwrap_or_else(|| panic!("no {name}")) + key.len();
    let rest = &tag[start..];
    rest[..rest.find('"').unwrap()].to_owned()
}

#[test]
fn install_package_payload_is_exact() {
    let built = Built::new("payload");
    let expected = [
        ".\t40755\t0\t0",
        "./Library\t40755\t0\t0",
        "./Library/LaunchDaemons\t40755\t0\t0",
        "./Library/LaunchDaemons/local.fseventsd-watchdog.plist\t100644\t0\t0",
        "./Library/PrivilegedHelperTools\t41755\t0\t0",
        "./Library/PrivilegedHelperTools/fseventsd-watchdog\t100755\t0\t0",
        "./Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall\t100755\t0\t0",
    ];
    assert_eq!(built.bom(), expected);
}

#[test]
fn payload_paths_match_common_constants() {
    let built = Built::new("constants");
    let common = support::read(COMMON);
    let paths: Vec<String> = built
        .bom()
        .iter()
        .map(|line| line.split('\t').next().unwrap().to_owned())
        .collect();
    for name in ["BIN_DST", "HELPER_DST", "PLIST_DST"] {
        let path = format!(".{}", support::constant(&common, name));
        assert!(
            paths.contains(&path),
            "{path} ({name}) is not in the payload"
        );
    }
    let id = support::constant(&common, "PKG_ID");
    assert_eq!(id, PKG_ID);
    assert_eq!(support::constant(&support::read(BUILD_PKG), "PKG_ID"), id);
    let info = text_of(&built.x("component.pkg/PackageInfo"));
    assert_eq!(attribute(&info, "identifier"), id);
    let info = text_of(&built.y("uninstall-component.pkg/PackageInfo"));
    assert_eq!(attribute(&info, "identifier"), format!("{id}.uninstall"));
}

#[test]
fn packaged_scripts_are_present_executable_and_self_contained() {
    let built = Built::new("scripts");
    let scratch = Scratch::new("scripts-assembled");
    let common = support::read(COMMON);
    let (_, common_rest) = common.split_once('\n').expect("common.sh has lines");

    assert_eq!(
        listing(&built.x("component.pkg/Scripts")),
        ["postinstall", "preinstall"]
    );
    for (name, template) in [
        ("preinstall", "pkg/preinstall.sh"),
        ("postinstall", "pkg/postinstall.sh"),
    ] {
        let path = built.x(&format!("component.pkg/Scripts/{name}"));
        assert_eq!(mode_of(&path), 0o755, "{name} mode");
        let text = text_of(&path);
        assert!(!sources_something(&text), "{name} loads a file");
        assert!(
            text.contains(common_rest),
            "{name} lacks common.sh verbatim"
        );
        assert_eq!(text, assembled(&scratch, template, "main \"$3\""), "{name}");
    }

    let postinstall = built.y("uninstall-component.pkg/Scripts/postinstall");
    assert_eq!(mode_of(&postinstall), 0o755, "uninstall postinstall mode");
    let text = text_of(&postinstall);
    assert!(text.ends_with("main --package \"$3\"\n"));
    assert!(!sources_something(&text));
    let terminal = assembled(&scratch, "pkg/uninstall-helper.sh", "main \"$@\"");
    assert_eq!(
        text.strip_suffix("main --package \"$3\"\n"),
        terminal.strip_suffix("main \"$@\"\n"),
        "the uninstall postinstall is the helper with the package last line"
    );

    assert_eq!(
        listing(&built.y("uninstall-component.pkg")),
        ["PackageInfo", "Scripts", "Scripts/postinstall"]
    );
    assert!(!built.y("uninstall-component.pkg/Bom").exists());
    assert!(!built.y("uninstall-component.pkg/Payload").exists());
}

#[test]
fn packaged_helper_equals_installed_form() {
    let built = Built::new("helper");
    let scratch = Scratch::new("helper-assembled");
    let payload = built.f(&format!("component.pkg/Payload/{HELPER_IN_PAYLOAD}"));
    assert_eq!(
        text_of(&payload),
        assembled(&scratch, "pkg/uninstall-helper.sh", "main \"$@\"")
    );
}

#[test]
fn distributions_in_built_packages() {
    let built = Built::new("distribution");
    let install = text_of(&built.x("Distribution"));
    let uninstall = text_of(&built.y("Distribution"));
    let shared = [
        "min=\"15.0\"",
        "hostArchitectures=\"arm64,x86_64\"",
        "<domains enable_localSystem=\"true\" enable_anywhere=\"false\" enable_currentUserHome=\"false\"/>",
    ];
    assert_has("install Distribution", &install, &shared);
    assert_has("uninstall Distribution", &uninstall, &shared);
    assert_os_check_in_volume_check("install Distribution", &install);
    assert_os_check_in_volume_check("uninstall Distribution", &uninstall);
    assert_has(
        "install Distribution",
        &install,
        &["<title>fseventsd-watchdog 9.8.7</title>"],
    );
    assert_has(
        "uninstall Distribution",
        &uninstall,
        &["<title>Uninstall fseventsd-watchdog</title>"],
    );
    assert!(!install.contains("<license"));
    assert!(!uninstall.contains("<license"));

    let info = text_of(&built.x("component.pkg/PackageInfo"));
    assert_eq!(attribute(&info, "version"), VERSION);
    assert_eq!(attribute(&info, "identifier"), PKG_ID);
    let info = text_of(&built.y("uninstall-component.pkg/PackageInfo"));
    assert_eq!(attribute(&info, "version"), VERSION);
    assert_eq!(
        attribute(&info, "identifier"),
        format!("{PKG_ID}.uninstall")
    );
}

#[test]
fn dist_is_the_ignored_default_output() {
    assert!(
        read(".gitignore").lines().any(|line| line == "dist/"),
        ".gitignore lacks the line dist/"
    );
    let script = read(BUILD_PKG);
    assert_eq!(
        script
            .lines()
            .filter(|line| *line == "out_dir=\"${3:-dist}\"")
            .count(),
        1
    );
}

#[test]
fn built_distributions_have_no_version_placeholder() {
    let built = Built::new("placeholder");
    assert!(!text_of(&built.x("Distribution")).contains("@VERSION@"));
    assert!(!text_of(&built.y("Distribution")).contains("@VERSION@"));
}

#[test]
fn payload_files_are_the_inputs() {
    let built = Built::new("inputs");
    assert_eq!(
        bytes_of(&built.f(&format!("component.pkg/Payload/{PLIST_IN_PAYLOAD}"))),
        bytes_of(&support::repo_path(
            "launchd/local.fseventsd-watchdog.plist"
        ))
    );
    assert_eq!(
        bytes_of(&built.f(&format!("component.pkg/Payload/{BINARY_IN_PAYLOAD}"))),
        bytes_of(Path::new(binary()))
    );
}

#[test]
fn build_pkg_rejects_bad_arguments() {
    let scratch = Scratch::new("bad-arguments");
    let link = scratch.path("link");
    std::os::unix::fs::symlink(binary(), &link).expect("symlink");
    let missing = scratch.path("missing");
    let cases: [(&str, &OsStr); 3] = [
        ("1.2", binary().as_ref()),
        (VERSION, missing.as_os_str()),
        (VERSION, link.as_os_str()),
    ];
    for (i, (version, input)) in cases.iter().enumerate() {
        let out_dir = scratch.path(&format!("out-{i}"));
        let out = run_build(&[version.as_ref(), input, out_dir.as_os_str()]);
        assert!(!out.status.success(), "case {i} was accepted");
        let pkgs = fs::read_dir(&out_dir)
            .map(|entries| {
                entries
                    .filter(|e| {
                        e.as_ref()
                            .unwrap()
                            .path()
                            .extension()
                            .is_some_and(|x| x == "pkg")
                    })
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(pkgs, 0, "case {i} left a package");
    }
}

#[test]
fn build_pkg_rejects_an_empty_installer_identity() {
    // Four arguments with an empty fourth (an unset
    // DEVELOPER_ID_INSTALLER_NAME in the release workflow) must not
    // silently build unsigned packages.
    let scratch = Scratch::new("empty-identity");
    let out_dir = scratch.path("out");
    let out = run_build(&[
        VERSION.as_ref(),
        binary().as_ref(),
        out_dir.as_os_str(),
        "".as_ref(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "build-pkg.sh: INSTALLER_IDENTITY is empty; give a Developer ID Installer identity name, or leave the argument out to build unsigned packages\n"
    );
    assert!(!out_dir.exists(), "an output folder was made");
}

/// Tools `build-pkg.sh` may call only by absolute path.
const BUILD_TOOLS: &[&str] = &["pkgbuild", "productbuild", "pkgutil", "sed", "mktemp"];

#[test]
fn build_pkg_is_strict_and_never_signs_the_binary_or_installs() {
    let text = read(BUILD_PKG);
    assert!(text.starts_with("#!/bin/bash\n"));
    let mode = mode_of(&support::repo_path(BUILD_PKG));
    assert!(mode & 0o100 != 0, "build-pkg.sh is executable");
    let first_code = text
        .lines()
        .position(|line| !support::code_of(line).trim().is_empty())
        .expect("script has code")
        + 1;
    assert_eq!(support::only_line(&text, "set -euo pipefail"), first_code);
    assert!(!sources_something(&text));

    for (i, line) in text.lines().enumerate() {
        let code = support::code_of(line);
        for token in code.split(|c: char| c.is_whitespace() || "();|&!{}<>".contains(c)) {
            assert!(
                !support::SYSTEM_TOOLS.contains(&token) && !BUILD_TOOLS.contains(&token),
                "{BUILD_PKG}:{}: `{token}` must be called by absolute path",
                i + 1
            );
            for banned in ["codesign", "installer", "sudo", "launchctl", "eval", "curl"] {
                assert!(
                    !token.ends_with(banned),
                    "{BUILD_PKG}:{}: `{token}` is not allowed",
                    i + 1
                );
            }
        }
    }

    // It refuses to run as root, before it reads or writes anything.
    let refusal = support::only_line(&text, "if [ \"${EUID}\" -eq 0 ]; then");
    let first_tool = text
        .lines()
        .position(|line| support::code_of(line).contains("/usr/bin/"))
        .expect("uses tools")
        + 1;
    assert!(refusal < first_tool);

    // The pinned tool calls.
    for needle in [
        "/usr/bin/pkgbuild --root",
        "--ownership recommended",
        "--install-location /",
        "--identifier \"${PKG_ID}\"",
        "/usr/bin/pkgbuild --nopayload",
        "--identifier \"${PKG_ID}.uninstall\"",
        "/usr/bin/sed \"s/@VERSION@/${version}/g\"",
        "/usr/bin/productbuild",
        "--sign \"${identity}\" --timestamp",
        "/usr/bin/mktemp -d",
    ] {
        assert!(text.contains(needle), "build-pkg.sh lacks {needle:?}");
    }

    // With an identity, the chain warning fails the build.
    let warning = support::only_line(&text, "unable to build chain to self-signed root");
    let line = text.lines().nth(warning - 1).unwrap();
    assert!(
        support::code_of(line).contains("/usr/bin/grep"),
        "the chain warning is matched by grep: {line}"
    );
}

#[test]
fn build_pkg_passes_shellcheck() {
    support::shellcheck(&[BUILD_PKG]);
}

/// CSS rules `(selector, body)` in `css`, flattening one media block.
fn css_rules(css: &str) -> Vec<(String, String)> {
    css.replace("}}", "}")
        .split('}')
        .filter_map(|rule| rule.rsplit_once('{'))
        .map(|(sel, body)| (sel.trim().to_string(), body.to_string()))
        .collect()
}

/// The `#rrggbb` value of CSS property `name` in `body`.
fn css_colour(body: &str, name: &str) -> Option<[f64; 3]> {
    let decl = body
        .split(';')
        .map(str::trim)
        .find_map(|d| d.strip_prefix(name)?.strip_prefix(':'))?;
    let v = u32::from_str_radix(decl.trim().strip_prefix('#')?, 16).ok()?;
    Some([(v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff].map(|c| f64::from(c) / 255.0))
}

fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let lum = |rgb: [f64; 3]| {
        let l = rgb.map(|c| {
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
    };
    let (la, lb) = (lum(a), lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Installer draws pane text white in dark mode, so any box with its own
/// background must also set its own text colour, in light and dark.
#[test]
fn pane_boxes_are_readable_in_light_and_dark_mode() {
    for path in PANES {
        let html = read(path);
        let style = html
            .split_once("<style>")
            .and_then(|(_, s)| s.split_once("</style>"))
            .unwrap_or_else(|| panic!("{path}: no style"))
            .0;
        let (light, dark) = style
            .split_once("@media (prefers-color-scheme:dark){")
            .unwrap_or_else(|| panic!("{path}: no dark-mode media query"));
        for (sel, body) in css_rules(light) {
            if body.contains("background") {
                assert!(
                    css_colour(&body, "color").is_some(),
                    "{path}: {sel} sets a background but no color"
                );
            }
        }
        for (scheme, css) in [("light", light), ("dark", dark)] {
            let body = css_rules(css)
                .into_iter()
                .find(|(sel, _)| sel == "pre")
                .unwrap_or_else(|| panic!("{path}: no {scheme} pre rule"))
                .1;
            let bg =
                css_colour(&body, "background").unwrap_or_else(|| panic!("{path} {scheme} bg"));
            let fg = css_colour(&body, "color").unwrap_or_else(|| panic!("{path} {scheme} fg"));
            let ratio = contrast(fg, bg);
            assert!(ratio >= 4.5, "{path}: {scheme} pre is {ratio:.2}:1");
        }
    }
}
