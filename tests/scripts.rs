//! Static checks of the installer, the uninstaller, the LaunchDaemon
//! plist and the README.
//!
//! Nothing here installs anything. The tests only read the files, ask
//! `bash -n` whether the scripts parse, and ask `plutil` (and
//! `shellcheck`, when it is installed) to check them. They never run
//! the scripts, `sudo` or `launchctl`.

use fseventsd_watchdog::config::PRODUCTION;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

/// Where the installed binary lives (plan, Global Constraints). It is
/// not in `Config` because the daemon never needs its own path.
const BINARY_PATH: &str = "/usr/local/libexec/fseventsd-watchdog";
/// The directory the binary is installed into.
const BINARY_DIR: &str = "/usr/local/libexec";
/// The directory launchd reads system daemons from.
const PLIST_DIR: &str = "/Library/LaunchDaemons";

const PLIST: &str = "launchd/local.fseventsd-watchdog.plist";
const INSTALL: &str = "scripts/install.sh";
const UNINSTALL: &str = "scripts/uninstall.sh";
const README: &str = "README.md";

/// System tools the scripts may only call by absolute path.
const SYSTEM_TOOLS: &[&str] = &[
    "sudo",
    "launchctl",
    "install",
    "mv",
    "rm",
    "cp",
    "chown",
    "chmod",
    "mkdir",
    "stat",
    "ls",
    "sleep",
    "awk",
    "grep",
    "tail",
    "cat",
    "dirname",
    "plutil",
    "test",
    "fseventsd-watchdog",
];

fn repo_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn read(relative: &str) -> String {
    let path = repo_path(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// The plist path the scripts must use: the launchd directory plus the
/// production label.
fn plist_path() -> String {
    format!("{PLIST_DIR}/{}.plist", PRODUCTION.own_label)
}

/// What the shell is reading at one point in a line.
enum Context {
    /// Inside double quotes: text, except that `$(` starts a command.
    Double,
    /// Inside single quotes: text only.
    Single,
    /// Inside `$( ... )`, with the number of open inner parentheses.
    Command(u32),
}

/// One script line with everything the shell would not run removed:
/// whole-line comments and the text inside quotes. What is left is the
/// commands and their unquoted words, so `echo "sudo ..."` does not
/// count as a use of sudo, while the command inside `"$(...)"` does.
fn code_of(line: &str) -> String {
    if line.trim_start().starts_with('#') {
        return String::new();
    }
    let mut code = String::new();
    let mut stack: Vec<Context> = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match stack.last_mut() {
            Some(Context::Single) => {
                if c == '\'' {
                    stack.pop();
                }
            }
            Some(Context::Double) => {
                if c == '"' {
                    stack.pop();
                } else if c == '$' && chars.peek() == Some(&'(') {
                    chars.next();
                    stack.push(Context::Command(0));
                    code.push(' ');
                }
            }
            Some(Context::Command(depth)) if c == '(' => {
                *depth += 1;
                code.push(c);
            }
            Some(Context::Command(depth)) if c == ')' => {
                if *depth == 0 {
                    stack.pop();
                    code.push(' ');
                } else {
                    *depth -= 1;
                    code.push(c);
                }
            }
            Some(Context::Command(_)) | None => match c {
                '"' => stack.push(Context::Double),
                '\'' => stack.push(Context::Single),
                _ => code.push(c),
            },
        }
    }
    code
}

#[test]
fn code_of_keeps_commands_and_drops_quoted_text() {
    assert_eq!(code_of("  # sudo rm"), "");
    assert_eq!(code_of("echo \"sudo rm\" 'sudo' x"), "echo   x");
    assert_eq!(
        code_of("a=\"$(/bin/ls -l \"${d}\")\" || die \"no\""),
        "a= /bin/ls -l   || die "
    );
    assert_eq!(code_of("n=\"$((n - 1))\""), "n= (n - 1) ");
    assert_eq!(code_of("x=$y"), "x=$y");
    assert_eq!(code_of("die \"it's ${x}\""), "die ");
}

/// The 1-based numbers of the lines whose code (see `code_of`) contains
/// `needle`.
fn code_lines_with(script: &str, needle: &str) -> Vec<usize> {
    script
        .lines()
        .enumerate()
        .filter(|(_, line)| code_of(line).contains(needle))
        .map(|(i, _)| i + 1)
        .collect()
}

/// The 1-based numbers of the lines that contain `needle` anywhere
/// (quoted or not), comments excluded.
fn lines_with(script: &str, needle: &str) -> Vec<usize> {
    script
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with('#') && line.contains(needle))
        .map(|(i, _)| i + 1)
        .collect()
}

/// The single line number where `needle` appears, or a panic that names
/// the needle.
fn only_line(script: &str, needle: &str) -> usize {
    let found = lines_with(script, needle);
    assert_eq!(found.len(), 1, "expected exactly one line with `{needle}`");
    found[0]
}

/// The value of a `readonly NAME="value"` line.
fn constant(script: &str, name: &str) -> String {
    let prefix = format!("readonly {name}=\"");
    let values: Vec<&str> = script
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .collect();
    assert_eq!(values.len(), 1, "expected exactly one `{prefix}...\"` line");
    values[0]
        .strip_suffix('"')
        .unwrap_or_else(|| panic!("`{name}` line must end with a quote"))
        .to_string()
}

/// The line number of the installer's real `cargo build --release`.
fn build_line(install: &str) -> usize {
    let found = code_lines_with(install, "cargo build --release");
    assert_eq!(found.len(), 1, "expected exactly one cargo build line");
    found[0]
}

/// Runs `plutil -extract <key> raw` on the plist. `Err` carries
/// plutil's message when the key is missing.
fn plist_value(key: &str) -> Result<String, String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(repo_path(PLIST))
        .output()
        .expect("run plutil");
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(text)
    } else {
        Err(text)
    }
}

#[test]
fn scripts_parse() {
    for script in [INSTALL, UNINSTALL] {
        let out = Command::new("/bin/bash")
            .arg("-n")
            .arg(repo_path(script))
            .output()
            .expect("run bash -n");
        assert!(
            out.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn scripts_are_executable_bash() {
    for script in [INSTALL, UNINSTALL] {
        let mode = std::fs::metadata(repo_path(script))
            .unwrap_or_else(|e| panic!("stat {script}: {e}"))
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "{script} must be executable");
        assert_eq!(mode & 0o022, 0, "{script} must not be group/other writable");
        assert!(
            read(script).starts_with("#!/bin/bash\n"),
            "{script} must start with #!/bin/bash"
        );
    }
}

#[test]
fn scripts_pass_shellcheck() {
    let found = Command::new("shellcheck").arg("--version").output();
    if found.is_err() {
        eprintln!("shellcheck is not installed; skipping (it is optional)");
        return;
    }
    for script in [INSTALL, UNINSTALL] {
        let out = Command::new("shellcheck")
            .args(["--shell=bash", "--severity=style"])
            .arg(repo_path(script))
            .output()
            .expect("run shellcheck");
        assert!(
            out.status.success(),
            "{script}:\n{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

#[test]
fn scripts_are_strict_and_use_absolute_tools() {
    for script in [INSTALL, UNINSTALL] {
        let text = read(script);
        let strict = only_line(&text, "set -euo pipefail");
        let first_code = text
            .lines()
            .position(|line| !code_of(line).trim().is_empty())
            .expect("script has code")
            + 1;
        assert_eq!(strict, first_code, "{script}: strict mode must come first");

        for (i, line) in text.lines().enumerate() {
            let code = code_of(line);
            for token in code.split(|c: char| c.is_whitespace() || "();|&!{}".contains(c)) {
                assert!(
                    !SYSTEM_TOOLS.contains(&token),
                    "{script}:{}: `{token}` must be called by absolute path",
                    i + 1
                );
                assert!(
                    token != "eval" && token != "curl" && token != "source" && token != ".",
                    "{script}:{}: `{token}` is not allowed",
                    i + 1
                );
            }
            // Every variable use is quoted: once quoted text is removed,
            // no `$` may be left (`$?` and `$1`-style uses are quoted too).
            assert!(
                !code.contains('$'),
                "{script}:{}: unquoted expansion in `{line}`",
                i + 1
            );
        }
        assert!(!text.contains("curl"), "{script} must not mention curl");
        assert!(!text.contains("eval"), "{script} must not mention eval");
    }
}

#[test]
fn plist_lints() {
    let out = Command::new("/usr/bin/plutil")
        .arg("-lint")
        .arg(repo_path(PLIST))
        .output()
        .expect("run plutil");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn plist_values() {
    let value = |key: &str| plist_value(key).unwrap_or_else(|e| panic!("{key}: {e}"));
    assert_eq!(value("Label"), "local.fseventsd-watchdog");
    assert_eq!(value("RunAtLoad"), "true");
    assert_eq!(value("KeepAlive"), "true");
    assert_eq!(value("ProcessType"), "Interactive");
    assert_eq!(value("ExitTimeOut"), "60");
    assert_eq!(value("StandardOutPath"), "/var/log/fseventsd-watchdog.log");
    assert_eq!(
        value("StandardErrorPath"),
        "/var/log/fseventsd-watchdog.log"
    );
    assert_eq!(value("ProgramArguments.0"), BINARY_PATH);
    // For an array, `raw` prints the number of elements.
    assert_eq!(value("ProgramArguments"), "1");
    assert!(plist_value("ProgramArguments.1").is_err());
}

#[test]
fn plist_has_only_the_expected_keys() {
    // An allow-list: a key such as Nice, LowPriorityIO, UserName,
    // EnvironmentVariables or WatchPaths must not slip in unnoticed.
    let text = read(PLIST);
    let mut keys: Vec<&str> = text
        .split("<key>")
        .skip(1)
        .map(|rest| rest.split("</key>").next().expect("closing tag"))
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "ExitTimeOut",
            "KeepAlive",
            "Label",
            "ProcessType",
            "ProgramArguments",
            "RunAtLoad",
            "StandardErrorPath",
            "StandardOutPath",
        ]
    );
}

#[test]
fn paths_match_production() {
    // The plist.
    let value = |key: &str| plist_value(key).unwrap_or_else(|e| panic!("{key}: {e}"));
    assert_eq!(value("Label"), PRODUCTION.own_label);
    assert_eq!(value("StandardOutPath"), PRODUCTION.log_file);
    assert_eq!(value("StandardErrorPath"), PRODUCTION.log_file);
    assert_eq!(
        PLIST,
        format!("launchd/{}.plist", PRODUCTION.own_label),
        "the plist file is named after the label"
    );

    // The scripts.
    let install = read(INSTALL);
    let uninstall = read(UNINSTALL);
    for (name, script) in [(INSTALL, &install), (UNINSTALL, &uninstall)] {
        assert_eq!(constant(script, "LABEL"), PRODUCTION.own_label, "{name}");
        assert_eq!(constant(script, "BIN_DST"), BINARY_PATH, "{name}");
        assert_eq!(constant(script, "PLIST_DST"), plist_path(), "{name}");
        assert_eq!(constant(script, "LOG_FILE"), PRODUCTION.log_file, "{name}");
        // launchctl is called by the same absolute path the daemon uses.
        assert!(
            !code_lines_with(script, &format!("{} ", PRODUCTION.launchctl)).is_empty(),
            "{name} must call {}",
            PRODUCTION.launchctl
        );
        // The temp names sit in the same directories as their targets,
        // so the final `mv` is a rename, and they are the same in both
        // scripts, so uninstall removes what a failed install left.
        let bin_tmp = constant(script, "BIN_TMP");
        let plist_tmp = constant(script, "PLIST_TMP");
        assert_eq!(bin_tmp, format!("{BINARY_DIR}/.fseventsd-watchdog.new"));
        assert_eq!(
            plist_tmp,
            format!("{PLIST_DIR}/.{}.new", PRODUCTION.own_label)
        );
        assert!(!plist_tmp.ends_with(".plist"), "launchd must not load it");
    }
    assert_eq!(constant(&install, "BIN_DIR"), BINARY_DIR);
    assert_eq!(constant(&install, "PLIST_DIR"), PLIST_DIR);
    assert_eq!(constant(&uninstall, "LOCK_FILE"), PRODUCTION.lock_path);

    // The hint the daemon prints names the installer by this path.
    assert!(repo_path(INSTALL).is_file());
}

#[test]
fn install_sudo_only_after_build() {
    let install = read(INSTALL);
    let build = build_line(&install);
    let sudo = code_lines_with(&install, "sudo");
    assert!(!sudo.is_empty(), "the installer must use sudo");
    assert!(
        sudo[0] > build,
        "first sudo (line {}) must come after the build (line {build})",
        sudo[0]
    );
    // Every use is the absolute path.
    assert_eq!(sudo, code_lines_with(&install, "/usr/bin/sudo "));
    // The build itself never runs under sudo.
    assert!(!code_of(install.lines().nth(build - 1).unwrap()).contains("sudo"));
}

#[test]
fn install_has_euid_and_tty_guards() {
    for script in [INSTALL, UNINSTALL] {
        let text = read(script);
        let first_sudo = code_lines_with(&text, "sudo")[0];
        let limit = if script == INSTALL {
            build_line(&text)
        } else {
            first_sudo
        };

        let euid = code_lines_with(&text, "-eq 0 ]");
        assert_eq!(euid.len(), 1, "{script}: one EUID check");
        assert!(
            text.lines()
                .nth(euid[0] - 1)
                .unwrap()
                .contains("\"${EUID}\" -eq 0 ]")
        );
        assert!(euid[0] < limit, "{script}: EUID check comes first");

        let tty = code_lines_with(&text, "[ -t 0 ]");
        assert_eq!(tty.len(), 1, "{script}: one terminal check");
        assert!(tty[0] < limit, "{script}: terminal check comes first");

        // Each guard refuses: the lines right after it say why and exit.
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines[euid[0]].trim_start().starts_with("die \""),
            "{script}"
        );
        assert!(lines[tty[0]].trim_start().starts_with("die \""), "{script}");
        assert!(lines[euid[0]].contains("it asks for sudo when needed"));
        assert!(lines[tty[0]].contains("sudo needs a terminal"));
    }
    assert!(read(INSTALL).contains("run as yourself from Terminal; it asks for sudo when needed"));
}

#[test]
fn install_refuses_directories_others_can_write() {
    let install = read(INSTALL);
    // The check itself: a real directory, owned by root, not writable
    // by group or others, with no ACL entry that allows anything.
    for needle in [
        "require_root_only_dir() {",
        "/usr/bin/stat -f '%u %Lp %HT' \"${dir}\"",
        "[ \"${kind}\" = \"Directory\" ] || die",
        "[ \"${owner}\" = \"0\" ] || die",
        "?[2367]? | ??[2367]) die",
        "/bin/ls -lde \"${dir}\"",
        "*\" allow \"*) die",
    ] {
        only_line(&install, needle);
    }
    // A mode that is not three octal digits is refused, not skipped.
    let shape = only_line(&install, "[0-7][0-7][0-7]) ;;");
    assert!(install.lines().nth(shape).unwrap().contains("*) die"));

    // Both install directories and every parent are checked before the
    // first sudo, in one loop.
    let first_sudo = code_lines_with(&install, "sudo")[0];
    let parents = only_line(
        &install,
        "for dir in \"/\" \"/usr\" \"/usr/local\" \"/Library\" \"${PLIST_DIR}\"; do",
    );
    assert!(parents < first_sudo);
    assert!(
        install
            .lines()
            .nth(parents)
            .unwrap()
            .contains("require_root_only_dir \"${dir}\"")
    );

    // The binary's directory may have to be created first, so it is
    // checked (again) after that and before anything is written to it.
    let checks = lines_with(&install, "require_root_only_dir \"${BIN_DIR}\"");
    assert_eq!(checks.len(), 2, "before sudo when present, and after mkdir");
    assert!(checks[0] < first_sudo);
    let created = only_line(
        &install,
        "/usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 0755 \"${BIN_DIR}\"",
    );
    assert!(created < checks[1]);

    // Nothing is stopped or written before the last check.
    let last_check = checks[1];
    for effect in [
        "bootout",
        "bootstrap",
        "/bin/mv",
        "/bin/rm",
        "\"${BUILT}\" \"${BIN_TMP}\"",
    ] {
        for line in lines_with(&install, effect) {
            if install.lines().nth(line - 1).unwrap().contains("step \"") {
                continue;
            }
            assert!(
                line > last_check,
                "`{effect}` (line {line}) must come after the directory checks"
            );
        }
    }
}

#[test]
fn install_refuses_odd_destinations() {
    // An existing destination that is a symlink or a directory would
    // make `mv` do something other than replace a file.
    let install = read(INSTALL);
    only_line(&install, "require_file_or_absent() {");
    let first_sudo = code_lines_with(&install, "sudo")[0];
    for dest in ["${BIN_DST}", "${PLIST_DST}"] {
        let line = only_line(&install, &format!("require_file_or_absent \"{dest}\""));
        assert!(line < first_sudo);
    }
}

#[test]
fn install_stops_the_old_job_by_plist_path() {
    let install = read(INSTALL);
    let by_path = only_line(
        &install,
        "/usr/bin/sudo /bin/launchctl bootout system \"${PLIST_DST}\"",
    );
    // The fallback by label exists only for a job whose plist is gone
    // or was loaded from somewhere else, and comes after the path form.
    let by_label = only_line(
        &install,
        "/usr/bin/sudo /bin/launchctl bootout \"system/${LABEL}\"",
    );
    assert!(by_path < by_label);
    // It waits until launchd no longer knows the job before replacing files.
    let wait = only_line(&install, "wait_until_unloaded || die");
    let copy = only_line(&install, "\"${BUILT}\" \"${BIN_TMP}\"");
    assert!(wait < copy);
}

#[test]
fn install_binary_goes_to_temp_name_then_mv() {
    let install = read(INSTALL);
    let copy = only_line(
        &install,
        "/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0755 \"${BUILT}\" \"${BIN_TMP}\"",
    );
    let rename = only_line(
        &install,
        "/usr/bin/sudo /bin/mv -f \"${BIN_TMP}\" \"${BIN_DST}\"",
    );
    assert!(copy < rename);

    let plist_copy = only_line(
        &install,
        "/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0644 \"${PLIST_SRC}\" \"${PLIST_TMP}\"",
    );
    let plist_rename = only_line(
        &install,
        "/usr/bin/sudo /bin/mv -f \"${PLIST_TMP}\" \"${PLIST_DST}\"",
    );
    assert!(rename < plist_copy && plist_copy < plist_rename);

    // Nothing else writes the destinations: the only `install` and `mv`
    // lines are the ones above plus the directory creation.
    assert_eq!(code_lines_with(&install, "/usr/bin/install ").len(), 3);
    assert_eq!(code_lines_with(&install, "/bin/mv ").len(), 2);
    assert!(code_lines_with(&install, "/bin/cp ").is_empty());
    assert!(code_lines_with(&install, "chmod").is_empty());
    assert!(code_lines_with(&install, "chown").is_empty());

    // The job is started from the installed plist, after both renames.
    let bootstrap = only_line(
        &install,
        "/usr/bin/sudo /bin/launchctl bootstrap system \"${PLIST_DST}\"",
    );
    assert!(plist_rename < bootstrap);
}

#[test]
fn install_says_plainly_when_the_watchdog_is_not_running() {
    let install = read(INSTALL);
    // A failed bootstrap ends the script with an error ...
    let bootstrap = only_line(
        &install,
        "/usr/bin/sudo /bin/launchctl bootstrap system \"${PLIST_DST}\"",
    );
    let line = install.lines().nth(bootstrap - 1).unwrap();
    assert!(
        line.trim_start().starts_with("if ! /usr/bin/sudo "),
        "{line}"
    );
    assert!(
        install
            .lines()
            .nth(bootstrap)
            .unwrap()
            .trim_start()
            .starts_with("die \"launchctl bootstrap failed")
    );
    // ... and the exit handler adds the plain statement.
    only_line(&install, "trap on_exit EXIT");
    only_line(&install, "The watchdog is NOT running.");
}

#[test]
fn install_runs_check_by_full_path_and_fails_with_it() {
    let install = read(INSTALL);
    let bootstrap = only_line(
        &install,
        "/usr/bin/sudo /bin/launchctl bootstrap system \"${PLIST_DST}\"",
    );
    let wait = only_line(&install, "index($0, \" start \")");
    let check = only_line(&install, "if /usr/bin/sudo \"${BIN_DST}\" --check; then");
    assert!(bootstrap < wait && wait < check);
    // The readiness wait is ten one-second tries.
    only_line(&install, "readonly START_WAIT_SECONDS=10");

    // After the check, a failure (or a missing start line) exits 1.
    let lines: Vec<&str> = install.lines().collect();
    let tail = lines[check..].join("\n");
    assert!(tail.contains("\"${check_ok}\" -ne 1 ] || [ \"${saw_start}\" -ne 1 ]"));
    assert!(tail.contains("exit 1"));
    assert_eq!(lines.last().copied(), Some("exit 0"));

    // The summary names the binary, the log, --check and the uninstaller.
    for needle in [
        "'Program:      %s\\n' \"${BIN_DST}\"",
        "'Log file:     %s\\n' \"${LOG_FILE}\"",
        "'Health check: sudo %s --check\\n' \"${BIN_DST}\"",
        "'Uninstall:    %s/scripts/uninstall.sh\\n' \"${REPO_DIR}\"",
    ] {
        assert!(tail.contains(needle), "summary must have {needle}");
    }
}

#[test]
fn install_echoes_each_step() {
    let install = read(INSTALL);
    // Every line that runs sudo is announced by a `step` line first,
    // with no other sudo line in between that has its own purpose.
    let steps = lines_with(&install, "step \"");
    for sudo in code_lines_with(&install, "/usr/bin/sudo ") {
        let line = install.lines().nth(sudo - 1).unwrap();
        // Read-only helpers (the log wait) are announced by their caller.
        if line.contains("/usr/bin/awk") {
            continue;
        }
        let before = steps.iter().rev().find(|&&s| s < sudo);
        let gap = sudo - before.copied().unwrap_or(0);
        assert!(
            before.is_some() && gap <= 4,
            "line {sudo} runs sudo without a `step` just before it"
        );
    }
}

#[test]
fn uninstall_removes_binary_plist_and_lock_and_keeps_log() {
    let uninstall = read(UNINSTALL);
    // Stops the job by plist path first.
    let by_path = only_line(
        &uninstall,
        "/usr/bin/sudo /bin/launchctl bootout system \"${PLIST_DST}\"",
    );
    let wait = only_line(&uninstall, "wait_until_unloaded || die");
    let removal = only_line(&uninstall, "/usr/bin/sudo /bin/rm -f \"${path}\"");
    assert!(by_path < wait && wait < removal);

    // One loop removes exactly these, and nothing else is removed.
    only_line(
        &uninstall,
        "for path in \"${BIN_DST}\" \"${PLIST_DST}\" \"${LOCK_FILE}\" \"${BIN_TMP}\" \"${PLIST_TMP}\"; do",
    );
    assert_eq!(code_lines_with(&uninstall, "/bin/rm ").len(), 1);
    assert!(!uninstall.contains("rm -r"), "no recursive removal");
    for line in uninstall.lines() {
        if line.contains("for path in") || code_of(line).contains("/bin/rm") {
            assert!(!line.contains("LOG_FILE"), "the log must be kept: {line}");
        }
    }
    // It says where the kept log is.
    only_line(&uninstall, "printf 'Kept the log: %s\\n' \"${LOG_FILE}\"");

    // Idempotent: removal is skipped for a path that is not there
    // (dangling symlinks count as there), and the job is only stopped
    // when launchd knows it.
    only_line(&uninstall, "[ -e \"${1}\" ] || [ -L \"${1}\" ]");
    let exists = lines_with(&uninstall, "if path_exists \"${path}\"; then");
    assert_eq!(exists.len(), 2, "once before removing, once to verify");
    assert!(exists[0] < removal && removal < exists[1]);
    let loaded = lines_with(&uninstall, "if job_loaded; then");
    assert!(!loaded.is_empty() && loaded[0] < by_path);
    // It verifies the result instead of assuming it.
    let still = only_line(&uninstall, "die \"${path} is still there\"");
    assert_eq!(still, exists[1] + 1);
    assert_eq!(uninstall.lines().last(), Some("exit 0"));
}

#[test]
fn readme_covers_the_required_items() {
    let readme = read(README);
    for needle in [
        // What it does and why.
        "event table has grown too large",
        "1 GiB",
        // Install from Terminal, not through an agent.
        "./scripts/install.sh",
        "Terminal",
        "not through an AI agent",
        // --check and when to run it.
        "sudo /usr/local/libexec/fseventsd-watchdog --check",
        "after a macOS update",
        "feels slow",
        // Background Items notice.
        "Background Items Added",
        "Login Items & Extensions",
        // Restart cost.
        "Time Machine",
        "rescan",
        // How to judge success.
        "restart reason=warning",
        "restarted",
        // Manual run while the watchdog is running.
        "already running",
        // Unsigned local build.
        "not signed",
        // Uninstall.
        "./scripts/uninstall.sh",
        // The files it installs.
        BINARY_PATH,
        PRODUCTION.log_file,
        PRODUCTION.lock_path,
    ] {
        assert!(readme.contains(needle), "README must mention `{needle}`");
    }
    assert!(readme.contains(&plist_path()));
}
