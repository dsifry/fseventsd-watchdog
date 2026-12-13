//! Static checks of the installer panes and the Distribution templates
//! (the package build tests are added beside these). Nothing here runs a
//! script or touches the system.

mod support;

use std::fs;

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
            "sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall",
            "#check",
        ],
    );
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
