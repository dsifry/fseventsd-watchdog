//! Checks on the project page `site/` (spec §8). The page is static HTML
//! and CSS, outside llvm-cov, so these tests read it as text and pin its
//! content: the download link, the section ids the Installer panes,
//! script messages and README link to, the trust section, no
//! overclaiming (DA3), no third-party content, and colour contrast.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn page() -> String {
    text(&root().join("site/index.html"))
}

fn css() -> String {
    text(&root().join("site/style.css"))
}

const REPO: &str = "https://github.com/dsifry/fseventsd-watchdog";
const DOWNLOAD: &str =
    "https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/fseventsd-watchdog.pkg";
const UNINSTALL_PKG: &str = "https://github.com/dsifry/fseventsd-watchdog/releases/latest/download/Uninstall-fseventsd-watchdog.pkg";
const PAGE_URL: &str = "dsifry.github.io/fseventsd-watchdog/#";

const SECTIONS: &[&str] = &[
    "problem",
    "is-this-you",
    "what-it-does",
    "trust",
    "what-youll-see",
    "check",
    "install-failed",
    "updating",
    "uninstall",
];

/// The text of every `<a>` whose `href` is exactly `href`, with inner tags
/// removed and whitespace collapsed.
fn link_texts(html: &str, href: &str) -> Vec<String> {
    let needle = format!("href=\"{href}\"");
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find(&needle) {
        let after = &rest[at + needle.len()..];
        let open_end = after.find('>').expect("tag closes");
        let body = &after[open_end + 1..];
        let close = body.find("</a>").expect("link closes");
        out.push(plain(&body[..close]));
        rest = &body[close..];
    }
    out
}

/// `html` without tags, whitespace collapsed to single spaces.
fn plain(html: &str) -> String {
    let mut s = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => s.push(c),
            _ => {}
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The contents of every `<span class="{class}">…</span>`.
fn slots(html: &str, class: &str) -> Vec<String> {
    let open = format!("<span class=\"{class}\">");
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find(&open) {
        let body = &rest[at + open.len()..];
        let close = body.find("</span>").expect("slot closes");
        out.push(body[..close].to_string());
        rest = &body[close..];
    }
    out
}

/// A real Team ID: ten capital letters and digits.
fn is_team_id(s: &str) -> bool {
    s.len() == 10
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// The value of every `name="…"` attribute in `html`.
fn attr_values(html: &str, name: &str) -> Vec<String> {
    let needle = format!(" {name}=\"");
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find(&needle) {
        let body = &rest[at + needle.len()..];
        let close = body.find('"').expect("attribute closes");
        out.push(body[..close].to_string());
        rest = &body[close..];
    }
    out
}

/// The part of the page from `<h2 id="{id}"` up to the next `<h2`.
fn section(html: &str, id: &str) -> String {
    let start = html
        .find(&format!("<h2 id=\"{id}\""))
        .unwrap_or_else(|| panic!("no section {id}"));
    let rest = &html[start + 3..];
    let end = rest.find("<h2").unwrap_or(rest.len());
    html[start..start + 3 + end].to_string()
}

#[test]
fn download_button_and_links() {
    let html = page();
    // The button is the problem part's only download link.
    assert_eq!(
        link_texts(&section(&html, "problem"), DOWNLOAD),
        vec!["Download installer (.pkg, macOS 15 or later)".to_string()]
    );
    assert!(html.contains("Apple silicon and Intel"));
    assert!(html.contains("GPL-3.0"));
    assert!(!link_texts(&html, REPO).is_empty(), "links the source");
    assert!(
        !link_texts(&html, &format!("{REPO}/releases")).is_empty(),
        "links all releases"
    );
    assert!(html.contains("Not sure you need it?"));
    let pointer = link_texts(&html, "#is-this-you");
    assert!(pointer.contains(&"Is this you?".to_string()), "{pointer:?}");
}

#[test]
fn required_sections_by_id() {
    let html = page();
    let mut last = 0;
    for id in SECTIONS {
        let needle = format!("<h2 id=\"{id}\"");
        assert_eq!(html.matches(&needle).count(), 1, "{needle}");
        let at = html.find(&needle).unwrap();
        assert!(at > last, "{id} is out of order");
        last = at;
    }
    assert_eq!(html.matches("<h1").count(), 1, "one page title");
}

#[test]
fn trust_section() {
    let html = page();
    let trust = section(&html, "trust");
    assert!(trust.contains("pkgutil --check-signature ~/Downloads/fseventsd-watchdog.pkg"));
    assert!(trust.contains("notariz"));
    assert!(trust.contains("SHA256SUMS"));
    assert!(trust.contains(&format!("{REPO}/actions/workflows/release.yml")));
    assert!(trust.contains("malware"), "notarization is a malware scan");
    // Browsers may rename a repeated download.
    assert!(trust.contains("fseventsd-watchdog-1.pkg"));
    // --ignore-missing is silent about a file it did not check.
    assert!(trust.contains("--ignore-missing"));
    // When the file is missing, shasum says "no file was verified" and
    // fails; only the exact OK line means the file was checked.
    assert!(trust.contains("anything else means your file was not checked"));
    assert!(!trust.contains("without saying so"));
    let ids = slots(&trust, "team-id");
    // Once in the prose, once in the verify command's expected output.
    assert!(ids.len() >= 2, "{ids:?}");
    for id in &ids {
        assert!(id == "TEAM-ID-PLACEHOLDER" || is_team_id(id), "{id}");
    }
    assert!(ids.iter().all(|id| id == &ids[0]), "{ids:?}");
}

#[test]
fn page_placeholders_filled_for_launch() {
    let html = page();
    let ids = slots(&html, "team-id");
    let names = slots(&html, "developer-name");
    assert!(!ids.is_empty() && !names.is_empty());
    for id in &ids {
        assert!(id == "TEAM-ID-PLACEHOLDER" || is_team_id(id), "{id}");
    }
    for name in &names {
        assert!(
            name == "DEVELOPER-NAME-PLACEHOLDER"
                || (!name.trim().is_empty() && !name.contains(['<', '>'])),
            "{name}"
        );
    }
    if std::env::var("FSW_RELEASE_PAGE").as_deref() == Ok("1") {
        assert!(!html.contains("TEAM-ID-PLACEHOLDER"));
        assert!(!html.contains("DEVELOPER-NAME-PLACEHOLDER"));
        assert!(ids.iter().all(|id| is_team_id(id)), "{ids:?}");
    }
}

#[test]
fn updating_and_uninstall() {
    let html = page();
    let updating = section(&html, "updating");
    assert!(updating.contains("/Library/PrivilegedHelperTools/fseventsd-watchdog --version"));
    assert!(updating.contains(&format!("{REPO}/releases.atom")));
    assert!(updating.contains(DOWNLOAD));
    let uninstall = section(&html, "uninstall");
    assert!(!link_texts(&uninstall, UNINSTALL_PKG).is_empty());
    assert!(uninstall.contains("sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall"));
    assert!(uninstall.contains("scripts/uninstall.sh"));
    assert!(uninstall.contains("/var/log/fseventsd-watchdog.log"));
    assert!(uninstall.contains("/var/run/fseventsd-watchdog"));
    // A folder-check refusal from the helper or the package points here.
    assert!(!link_texts(&uninstall, "#unsafe-folder").is_empty());
    // The Terminal helper prints its errors in Terminal itself.
    assert!(uninstall.contains("prints its messages in Terminal"));
    // An uninstall refusal never says "not safe"; the cue quotes its
    // own ending.
    let helper = text(&root().join("pkg/uninstall-helper.sh"));
    assert!(helper.contains(UNINSTALL_REFUSAL));
    assert!(uninstall.contains(UNINSTALL_REFUSAL));
    assert!(!uninstall.contains("says a folder is not safe"));
}

/// How the package's folder-check refusals end, in pkg/preinstall.sh.
const INSTALL_REFUSAL: &str = "it is not safe to install there";
/// How the uninstallers' folder-check refusals start their ending.
const UNINSTALL_REFUSAL: &str = "nothing was stopped or removed";
/// How every "old copy left in place" line in pkg/lib/common.sh ends.
const OLD_COPY_LEFT: &str = "it is not running, so delete it yourself if you want it gone";
/// The reasons in an "old copy left in place" line printed before, or
/// instead of, a passing check of the folders above the old copy: the
/// folders may be changeable by others, so deleting it as root is not
/// safe.
const OLD_COPY_UNSAFE: &[&str] = &[
    "a folder above it can be changed by users other than root",
    "it is not a plain file",
];
/// The one reason printed after the folder check passed: deleting a
/// recognised path is fine then.
const OLD_COPY_SAFE: &str = "could not remove";

#[test]
fn old_copy_guidance() {
    let html = page();
    let common = text(&root().join("pkg/lib/common.sh"));
    let failed = section(&html, "install-failed");
    let at = failed
        .find("<h3 id=\"old-copy\"")
        .expect("an old-copy part inside #install-failed");
    let end = failed[at..]
        .find("<h3 id=\"unsafe-folder\"")
        .expect("then unsafe-folder");
    let part = &failed[at..at + end];
    for reason in OLD_COPY_UNSAFE.iter().chain([&OLD_COPY_SAFE]) {
        assert!(common.contains(reason), "the scripts say: {reason}");
        assert!(part.contains(reason), "the page quotes: {reason}");
    }
    // `sudo rm` only ever goes with "could not remove", never with a
    // reason where the folders above may be changeable by others.
    let items: Vec<&str> = part.split("<li>").skip(1).collect();
    for item in &items {
        if OLD_COPY_UNSAFE.iter().any(|r| item.contains(r)) {
            assert!(!item.contains("sudo rm"), "{item}");
            assert!(item.contains("leave it in place"), "{item}");
            assert!(item.contains("open an issue"), "{item}");
        }
        if item.contains("sudo rm") {
            assert!(item.contains(OLD_COPY_SAFE), "{item}");
            assert!(item.contains("If you recognise the path"), "{item}");
        }
    }
    assert!(
        items
            .iter()
            .any(|i| i.contains(OLD_COPY_SAFE) && i.contains("sudo rm"))
    );
    assert!(!part.split("<li>").next().unwrap_or("").contains("sudo rm"));
}

/// The folder-check refusals in `pkg/lib/common.sh`, as the page quotes
/// them, with the command that restores macOS's default for each.
const REFUSALS: &[(&str, &str)] = &[
    ("is not owned by root", "sudo chown root:wheel"),
    ("is writable by its group or by everyone", "sudo chmod go-w"),
    (
        "has an access-control entry that allows other users in",
        "sudo chmod -a# N FOLDER",
    ),
];

#[test]
fn unsafe_folder_guidance() {
    let html = page();
    let common = text(&root().join("pkg/lib/common.sh"));
    let failed = section(&html, "install-failed");
    let at = failed
        .find("<h3 id=\"unsafe-folder\"")
        .expect("an unsafe-folder part inside #install-failed");
    let part = &failed[at..];
    for (message, fix) in REFUSALS {
        assert!(common.contains(message), "the scripts say: {message}");
        assert!(part.contains(message), "the page quotes: {message}");
        assert!(part.contains(fix), "{fix}");
    }
    // Only the entry that allows is removed: the refusal only fires on
    // " allow " entries, and `chmod -N` would also drop any `deny` entry.
    // These folders normally have no entries at all (checked on a Mac),
    // so the page makes no claim about stock entries.
    assert!(part.contains("ls -led FOLDER"), "list the numbered entries");
    assert!(part.contains("normally have no extra rules"));
    assert!(part.contains("Do not remove rules that say <code>deny</code>"));
    assert!(!part.contains("chmod -N"), "never remove every entry");
    assert!(!part.contains("deny delete"), "no unverified stock entry");
    assert!(part.contains(&format!("{REPO}/issues")));
    assert!(part.contains("not one you recognise"));
    assert!(part.contains("run the installer again"));
}

#[test]
fn install_failed_section() {
    let html = page();
    let failed = section(&html, "install-failed");
    for needle in [
        "Login Items &amp; Extensions",
        "Installer Log",
        "Show All Logs",
        "fseventsd-watchdog:",
    ] {
        assert!(failed.contains(needle), "{needle}");
    }
    // The cue for a folder refusal quotes how the refusals end.
    let preinstall = text(&root().join("pkg/preinstall.sh"));
    assert!(preinstall.contains(INSTALL_REFUSAL));
    assert!(failed.contains(INSTALL_REFUSAL));
    assert!(failed.contains(UNINSTALL_REFUSAL));
    assert!(!failed.contains("says a folder is not safe"));
    // An old copy left in place after a successful install.
    let common = text(&root().join("pkg/lib/common.sh"));
    assert!(common.contains(OLD_COPY_LEFT));
    assert!(failed.contains(OLD_COPY_LEFT));
    assert!(failed.contains("The install itself worked"));
    assert!(failed.contains("open an issue"));
}

#[test]
fn check_section() {
    let html = page();
    let check = section(&html, "check");
    assert!(check.contains("Activity Monitor"));
    assert!(check.contains("sudo /Library/PrivilegedHelperTools/fseventsd-watchdog --check"));
    assert!(check.contains("Terminal"));
    assert!(check.contains("\nOK\n"), "an OK example");
}

#[test]
fn hixie_and_footer() {
    let html = page();
    assert!(section(&html, "what-it-does").contains("Hixie"));
    let footer_at = html.find("<footer").expect("a footer");
    let footer = &html[footer_at..];
    assert!(footer.contains("not affiliated with Apple"));
    assert!(footer.contains("https://developer.apple.com/forums/thread/849819"));
    assert!(footer.contains("https://github.com/Hixie/contraptions/tree/main/fseventsd-watchdog"));
    assert!(footer.contains("https://github.com/talkstream/fseventsd-runaway"));
}

#[test]
fn what_youll_see_cost_and_when_to_uninstall() {
    let html = page();
    let see = section(&html, "what-youll-see");
    assert!(see.contains("Background Items Added"));
    assert!(see.contains("again after an upgrade"));
    assert!(see.contains("turn it back on"));
    assert!(!slots(&see, "developer-name").is_empty());
    for needle in ["Time Machine", "deep scan", "Apple ships a fix"] {
        assert!(html.contains(needle), "{needle}");
    }
}

#[test]
fn no_overclaiming() {
    let html = page();
    for bad in [
        "Spotlight",
        "Time Machine stall",
        "Apple-approved",
        "reviewed by Apple",
        "approved by Apple",
    ] {
        assert!(!html.contains(bad), "{bad}");
    }
}

#[test]
fn names_no_version_or_run() {
    let html = page();
    let cargo = text(&root().join("Cargo.toml"));
    let version = cargo
        .lines()
        .find_map(|l| l.strip_prefix("version = \""))
        .and_then(|v| v.strip_suffix('"'))
        .expect("Cargo version");
    assert!(!html.contains(version), "{version}");
    for bad in ["/releases/tag/", "/actions/runs/", "/commit/"] {
        assert!(!html.contains(bad), "{bad}");
    }
}

/// Every `dsifry.github.io/fseventsd-watchdog/#<id>` under `dir`.
fn anchors_in(path: &Path, out: &mut Vec<(PathBuf, String)>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).expect("read dir") {
            anchors_in(&entry.expect("entry").path(), out);
        }
        return;
    }
    let body = text(path);
    let mut rest = body.as_str();
    while let Some(at) = rest.find(PAGE_URL) {
        rest = &rest[at + PAGE_URL.len()..];
        let id: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        out.push((path.to_path_buf(), id));
    }
}

#[test]
fn every_linked_anchor_exists() {
    let html = page();
    let ids = attr_values(&html, "id");
    let mut links = Vec::new();
    for p in ["pkg", "src/types.rs", "README.md", "site/index.html"] {
        anchors_in(&root().join(p), &mut links);
    }
    // The packages link to #check, #install-failed and #uninstall.
    assert!(links.len() >= 3, "{links:?}");
    for href in attr_values(&html, "href") {
        if let Some(id) = href.strip_prefix('#') {
            links.push((root().join("site/index.html"), id.to_string()));
        }
    }
    for (path, id) in &links {
        assert!(
            ids.contains(id),
            "{}: #{id} is not on the page",
            path.display()
        );
    }
}

#[test]
fn no_external_scripts_fonts_or_trackers() {
    let html = page();
    let style = css();
    let lower = html.to_lowercase();
    assert!(!lower.contains("<script"));
    assert!(!lower.contains("<iframe"));
    for text in [&html, &style] {
        assert!(!text.contains("@import"));
        assert!(!text.contains("fonts.googleapis"));
        assert!(!text.contains("@font-face"));
    }
    let mut rest = lower.as_str();
    let mut links = 0;
    while let Some(at) = rest.find("<link") {
        let tag = &rest[at..at + rest[at..].find('>').expect("tag closes")];
        assert!(!tag.contains("://") && !tag.contains("\"//"), "{tag}");
        links += 1;
        rest = &rest[at + 1..];
    }
    assert!(links >= 1, "the stylesheet is linked");
    assert!(html.contains("<link rel=\"stylesheet\" href=\"style.css\">"));
    for src in attr_values(&html, "src") {
        assert!(!src.contains("://") && !src.starts_with("//"), "{src}");
    }
    assert!(!style.contains("url("), "the stylesheet loads nothing");
}

#[test]
fn accessibility_basics() {
    let html = page();
    let style = css();
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<html lang=\"en\">"));
    assert!(html.contains("<meta name=\"viewport\""));
    assert!(html.contains("<main"));
    assert!(style.contains(":focus-visible"));
    assert!(style.contains("prefers-color-scheme: dark"));
    assert!(style.contains("prefers-reduced-motion") || !style.contains("transition"));
    // Link text says where it goes.
    for vague in [">here<", ">click here<", ">this link<", ">link<"] {
        assert!(!html.to_lowercase().contains(vague), "{vague}");
    }
}

/// The `#rrggbb` value of `--name` in `block`.
fn colour(block: &str, name: &str) -> [f64; 3] {
    let needle = format!("--{name}: #");
    let at = block.find(&needle).unwrap_or_else(|| panic!("no --{name}"));
    let hex = &block[at + needle.len()..at + needle.len() + 6];
    let v = u32::from_str_radix(hex, 16).unwrap_or_else(|e| panic!("--{name}: {e}"));
    [(v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff].map(|c| f64::from(c) / 255.0)
}

/// WCAG 2 relative luminance.
fn luminance(rgb: [f64; 3]) -> f64 {
    let lin = rgb.map(|c| {
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
}

fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[test]
fn colours_have_enough_contrast_in_light_and_dark() {
    let style = css();
    let dark_at = style
        .find("prefers-color-scheme: dark")
        .expect("a dark scheme");
    let (light, dark) = style.split_at(dark_at);
    // Every text colour against every background it is drawn on.
    let pairs = [
        ("ink", "bg"),
        ("muted", "bg"),
        ("link", "bg"),
        ("ink", "panel"),
        ("muted", "panel"),
        ("link", "panel"),
        ("ink", "code-bg"),
        ("button-ink", "button-bg"),
        ("leak", "bg"),
        ("calm", "bg"),
    ];
    for (scheme, block) in [("light", light), ("dark", dark)] {
        for (fg, bg) in pairs {
            let ratio = contrast(colour(block, fg), colour(block, bg));
            assert!(ratio >= 4.5, "{scheme}: --{fg} on --{bg} is {ratio:.2}:1");
        }
    }
}
