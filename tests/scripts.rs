//! Static checks of the installer, the uninstaller, the root-side
//! logic they share (`pkg/lib/common.sh`), the LaunchDaemon plist and
//! the README.
//!
//! Nothing here installs anything. The tests only read the files, ask
//! `bash -n` whether the scripts parse, and ask `plutil` (and
//! `shellcheck`, when it is installed) to check them. They never run
//! the scripts, `sudo` or `launchctl`.
//!
//! A few tests do run shell code: small functions copied out of
//! `common.sh` (and the script under test), with every system tool
//! replaced by a fake (see `support::run_functions`, which refuses to
//! run anything else).

mod support;

use fseventsd_watchdog::config::PRODUCTION;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use support::{
    Harness, OddDir, SYSTEM_TOOLS, ShellRun, calls, code_lines_with, code_of, constant,
    defined_functions, function_body, function_text, guard_refuses, harness_code, lines_with,
    odd_dir_prelude, only_line, read, repo_path, run_functions, run_functions_env,
};

/// Where the installed binary lives (plan, Global Constraints). It is
/// not in `Config` because the daemon never needs its own path.
const BINARY_PATH: &str = "/Library/PrivilegedHelperTools/fseventsd-watchdog";
/// The directory the binary is installed into.
const BINARY_DIR: &str = "/Library/PrivilegedHelperTools";
/// Where versions before the move installed the binary, and the temp
/// name an interrupted install there could have left (DC7).
const OLD_BINARY_PATH: &str = "/usr/local/libexec/fseventsd-watchdog";
const OLD_BINARY_TMP: &str = "/usr/local/libexec/.fseventsd-watchdog.new";
/// The directory launchd reads system daemons from.
const PLIST_DIR: &str = "/Library/LaunchDaemons";

const PLIST: &str = "launchd/local.fseventsd-watchdog.plist";
const INSTALL: &str = "scripts/install.sh";
const UNINSTALL: &str = "scripts/uninstall.sh";
const COMMON: &str = "pkg/lib/common.sh";
const README: &str = "README.md";

/// The one line each source script loads `common.sh` with, and the
/// shellcheck directive right above it.
const SOURCE_COMMON: &str = "source \"${REPO_DIR}/pkg/lib/common.sh\"";
const SOURCE_DIRECTIVE: &str = "# shellcheck source=pkg/lib/common.sh";

/// The prefix of every root command in `common.sh`: `/usr/bin/sudo` in
/// the source scripts, nothing in root-run scripts.
const AS_ROOT: &str = "${AS_ROOT:+\"$AS_ROOT\"} ";

/// The functions `common.sh` defines (A3 adds `remove_old_location`,
/// A4 `forget_receipt`). No including script defines any of them.
const COMMON_FUNCTIONS: &[&str] = &[
    "path_exists",
    "query_job",
    "job_loaded_or_die",
    "wait_until_unloaded",
    "die_not_unloaded",
    "require_root_only_dir",
    "require_root_only_parents",
    "require_file_or_absent",
    "require_plain_file",
    "plan_removal",
    "planned",
    "stop_job",
    "start_job_and_wait_for_start_line",
    "remove_old_location",
    "forget_receipt",
];

/// The constants `common.sh` holds; no including script repeats them.
const COMMON_CONSTANTS: &[&str] = &[
    "LABEL",
    "BIN_DIR",
    "BIN_DST",
    "BIN_TMP",
    "PLIST_DIR",
    "PLIST_DST",
    "PLIST_TMP",
    "LOG_FILE",
    "LOCK_DIR",
    "UNLOAD_WAIT_SECONDS",
    "START_WAIT_SECONDS",
    "LAUNCHCTL_NO_SUCH_JOB",
    "OLD_BIN_DST",
    "OLD_BIN_TMP",
    "HELPER_DST",
    "HELPER_TMP",
    "PKG_ID",
];

/// The uninstaller's check that it runs from its own repository, so the
/// common.sh it loads is the one beside it.
const UNINSTALL_REPO_CHECK: &str = "[ \"${REPO_DIR}/scripts/uninstall.sh\" -ef \"${running_script}\" ] && [ -f \"${REPO_DIR}/pkg/lib/common.sh\" ] || die \"run this from the fseventsd-watchdog repository (scripts/uninstall.sh)\"";

const SC2329: &str = "# shellcheck disable=SC2329  # not every including script calls it";
const SC2034: &str = "# shellcheck disable=SC2034";

/// The exact calls of the shared stop sequence in each script.
const INSTALL_STOP: &str = "stop_job \"The installed watchdog was not stopped and no files were replaced.\" \"The installed watchdog may have been stopped just now; no files were replaced.\" \"no files were replaced\"";
const UNINSTALL_STOP: &str = "stop_job \"Nothing was changed.\" \"The watchdog may have been stopped just now; no files were removed.\" \"no files were removed\"";
/// The installer's call of the shared start sequence (today's text).
const INSTALL_START: &str = "start_job_and_wait_for_start_line || die \"launchctl bootstrap failed. If macOS showed a Background Items notice, check that the item is turned on in System Settings > General > Login Items & Extensions\"";
/// The bootstrap line in `common.sh`.
const BOOTSTRAP: &str =
    "if ! ${AS_ROOT:+\"$AS_ROOT\"} /bin/launchctl bootstrap system \"${PLIST_DST}\"; then";
const BOOTOUT_BY_PATH: &str =
    "${AS_ROOT:+\"$AS_ROOT\"} /bin/launchctl bootout system \"${PLIST_DST}\" || true";
const BOOTOUT_BY_LABEL: &str =
    "${AS_ROOT:+\"$AS_ROOT\"} /bin/launchctl bootout \"system/${LABEL}\" || true";

/// Where the installer assembles the uninstall helper, as the user,
/// inside the repository (spec §2, §4).
const HELPER_BUILT: &str =
    "readonly HELPER_BUILT=\"${REPO_DIR}/target/pkg/fseventsd-watchdog-uninstall\"";
const HELPER_MKDIR: &str = "/bin/mkdir -p \"${REPO_DIR}/target/pkg\"";
const HELPER_ASSEMBLE: &str = "\"${REPO_DIR}/scripts/assemble.sh\" \"${REPO_DIR}/pkg/uninstall-helper.sh\" \"${HELPER_BUILT}\" 'main \"$@\"'";
const HELPER_CHECK: &str = "require_plain_file \"${HELPER_BUILT}\"";
const HELPER_COPY: &str =
    "/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0755 \"${HELPER_BUILT}\" \"${HELPER_TMP}\"";
const HELPER_RENAME: &str = "/usr/bin/sudo /bin/mv -f \"${HELPER_TMP}\" \"${HELPER_DST}\"";
/// The installer's one `rm` as root: the three temp names.
const INSTALL_TEMPS_RM: &str =
    "/usr/bin/sudo /bin/rm -f \"${BIN_TMP}\" \"${PLIST_TMP}\" \"${HELPER_TMP}\"";

/// The plist path the scripts must use: the launchd directory plus the
/// production label.
fn plist_path() -> String {
    format!("{PLIST_DIR}/{}.plist", PRODUCTION.own_label)
}

/// The 1-based lines outside any function definition that call `name`.
fn call_lines(script: &str, name: &str) -> Vec<usize> {
    let opening = format!("{name}() {{");
    script
        .lines()
        .enumerate()
        .filter(|(_, line)| *line != opening && calls(line, name))
        .map(|(i, _)| i + 1)
        .collect()
}

/// The 0-based index of the one line of `body` that contains `needle`.
fn body_line(body: &str, needle: &str) -> usize {
    let found: Vec<usize> = body
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(needle))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one line with `{needle}` in:\n{body}"
    );
    found[0]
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

/// The line number of the installer's real `cargo build --release`.
fn build_line(install: &str) -> usize {
    let found = code_lines_with(install, "cargo build --release");
    assert_eq!(found.len(), 1, "expected exactly one cargo build line");
    found[0]
}

/// The installer's one `sudo` line that needs no password and gives no
/// rights: `sudo -k` forgets a saved password. It runs before the
/// build; every other `sudo` line comes after it.
const DROP_SUDO_TICKET: &str = "/usr/bin/sudo -k";

/// The line number of the installer's first `sudo` that acts as root
/// (so not the `sudo -k` line).
fn first_root_sudo(install: &str) -> usize {
    let lines: Vec<&str> = install.lines().collect();
    code_lines_with(install, "sudo")
        .into_iter()
        .find(|&n| lines[n - 1].trim() != DROP_SUDO_TICKET)
        .expect("the installer must use sudo")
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
    for script in [INSTALL, UNINSTALL, COMMON] {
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
    // common.sh is only ever sourced or inlined, never run.
    let mode = std::fs::metadata(repo_path(COMMON))
        .unwrap_or_else(|e| panic!("stat {COMMON}: {e}"))
        .permissions()
        .mode();
    assert!(mode & 0o400 != 0, "{COMMON} is readable by its owner");
    assert_eq!(mode & 0o111, 0, "{COMMON} is executable by no one");
    assert_eq!(mode & 0o022, 0, "{COMMON} is writable by group/other");
    assert_eq!(
        read(COMMON).lines().next(),
        Some("# shellcheck shell=bash"),
        "{COMMON}: line 1, and no shebang"
    );
}

#[test]
fn scripts_pass_shellcheck() {
    // `-x` follows the `source` line but does not report problems in
    // the sourced file, so common.sh is also checked on its own.
    support::shellcheck(&[INSTALL, UNINSTALL, COMMON]);
}

#[test]
fn scripts_are_strict_and_use_absolute_tools() {
    for script in [INSTALL, UNINSTALL, COMMON] {
        let text = read(script);
        if script != COMMON {
            let strict = only_line(&text, "set -euo pipefail");
            let first_code = text
                .lines()
                .position(|line| !code_of(line).trim().is_empty())
                .expect("script has code")
                + 1;
            assert_eq!(strict, first_code, "{script}: strict mode must come first");
            // The one allowed `source`: common.sh, from the repository.
            assert_eq!(
                code_lines_with(&text, "source"),
                [only_line(&text, SOURCE_COMMON)],
                "{script}"
            );
        }

        for (i, line) in text.lines().enumerate() {
            let code = code_of(line);
            let sourcing = script != COMMON && line == SOURCE_COMMON;
            for token in code.split(|c: char| c.is_whitespace() || "();|&!{}".contains(c)) {
                assert!(
                    !SYSTEM_TOOLS.contains(&token),
                    "{script}:{}: `{token}` must be called by absolute path",
                    i + 1
                );
                if sourcing && token == "source" {
                    continue;
                }
                assert!(
                    token != "eval" && token != "curl" && token != "source" && token != ".",
                    "{script}:{}: `{token}` is not allowed",
                    i + 1
                );
            }
            // Every variable use is quoted: once quoted text is removed,
            // no `$` may be left (`$?` and `$1`-style uses are quoted too).
            // The root prefix `${AS_ROOT:+"$AS_ROOT"}` is the one
            // exception: it is unquoted on purpose, so that an empty
            // value adds no empty argument.
            assert!(
                !code.replace("${AS_ROOT:+}", "").contains('$'),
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

    // The constants, which both scripts take from common.sh.
    let common = read(COMMON);
    assert_eq!(constant(&common, "LABEL"), PRODUCTION.own_label);
    assert_eq!(constant(&common, "BIN_DST"), BINARY_PATH);
    // The job runs the file the scripts install.
    assert_eq!(value("ProgramArguments.0"), constant(&common, "BIN_DST"));
    assert_eq!(constant(&common, "PLIST_DST"), plist_path());
    assert_eq!(constant(&common, "LOG_FILE"), PRODUCTION.log_file);
    // launchctl is called by the same absolute path the daemon uses.
    assert!(
        !code_lines_with(&common, &format!("{} ", PRODUCTION.launchctl)).is_empty(),
        "{COMMON} must call {}",
        PRODUCTION.launchctl
    );
    // The temp names sit in the same directories as their targets, so
    // the final `mv` is a rename, and both scripts use the same ones,
    // so uninstall removes what a failed install left.
    let bin_tmp = constant(&common, "BIN_TMP");
    let plist_tmp = constant(&common, "PLIST_TMP");
    assert_eq!(bin_tmp, format!("{BINARY_DIR}/.fseventsd-watchdog.new"));
    assert_eq!(
        bin_tmp,
        "/Library/PrivilegedHelperTools/.fseventsd-watchdog.new"
    );
    // The old location, which only remove_old_location looks at.
    assert_eq!(constant(&common, "OLD_BIN_DST"), OLD_BINARY_PATH);
    assert_eq!(constant(&common, "OLD_BIN_TMP"), OLD_BINARY_TMP);
    assert_eq!(
        plist_tmp,
        format!("{PLIST_DIR}/.{}.new", PRODUCTION.own_label)
    );
    assert!(!plist_tmp.ends_with(".plist"), "launchd must not load it");
    assert_eq!(constant(&common, "BIN_DIR"), BINARY_DIR);
    assert_eq!(constant(&common, "PLIST_DIR"), PLIST_DIR);
    // The lock folder, as the daemon makes it. The uninstaller only
    // names it (to say that it is kept); see
    // uninstall_never_touches_the_lock.
    // The uninstall helper and its temp name, beside the program, and
    // the installer package's id (whose receipt uninstall forgets).
    assert_eq!(
        constant(&common, "HELPER_DST"),
        "/Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall"
    );
    assert_eq!(
        constant(&common, "HELPER_TMP"),
        "/Library/PrivilegedHelperTools/.fseventsd-watchdog-uninstall.new"
    );
    assert_eq!(
        constant(&common, "PKG_ID"),
        "io.github.dsifry.fseventsd-watchdog"
    );
    assert_eq!(constant(&common, "LOCK_DIR"), PRODUCTION.lock_dir);
    assert_eq!(PRODUCTION.lock_dir, "/var/run/fseventsd-watchdog");
    assert_eq!(PRODUCTION.lock_name, "lock");

    // The hint the daemon prints names the installer by this path.
    assert!(repo_path(INSTALL).is_file());
}

#[test]
fn source_scripts_source_common_and_define_none_of_its_functions() {
    let common = read(COMMON);
    let mut resolutions = Vec::new();
    for script in [INSTALL, UNINSTALL] {
        let text = read(script);
        let lines: Vec<&str> = text.lines().collect();
        // Exactly one code line loads common.sh, with the directive that
        // lets shellcheck -x follow it right above.
        let source = only_line(&text, SOURCE_COMMON);
        assert_eq!(lines[source - 1], SOURCE_COMMON, "{script}");
        // (The uninstaller also checks, just before, that common.sh is
        // there; see uninstall_refuses_a_copy_outside_its_repository.)
        let mentions: Vec<usize> = lines_with(&text, "common.sh")
            .into_iter()
            .filter(|&n| lines[n - 1] != UNINSTALL_REPO_CHECK)
            .collect();
        assert_eq!(mentions, [source], "{script}");
        assert_eq!(lines[source - 2], SOURCE_DIRECTIVE, "{script}");
        // Everything common.sh expects from its includer comes first.
        for def in [
            "die() {",
            "step() {",
            "fail_closed() {",
            "readonly REFUSAL=",
            "readonly AGAIN=",
            "readonly AS_ROOT=\"/usr/bin/sudo\"",
        ] {
            assert!(only_line(&text, def) < source, "{script}: `{def}`");
        }
        assert_eq!(constant(&text, "AGAIN"), "run this again", "{script}");
        // The source scripts talk to a Terminal user: failing closed is
        // the same as any other error.
        assert_eq!(
            function_text(&text, "fail_closed"),
            "fail_closed() {\n  die \"${1}\"\n}\n",
            "{script}"
        );
        // Nothing of common.sh is defined a second time.
        for name in COMMON_FUNCTIONS {
            assert!(
                lines_with(&text, &format!("{name}() {{")).is_empty(),
                "{script} defines {name}"
            );
            only_line(&common, &format!("{name}() {{"));
        }
        for name in COMMON_CONSTANTS {
            assert!(
                lines_with(&text, &format!("readonly {name}=")).is_empty(),
                "{script} sets {name}"
            );
            only_line(&common, &format!("readonly {name}="));
        }
        // The repository is found the same way in both.
        let from = only_line(&text, "script_path=\"${BASH_SOURCE[0]}\"");
        let to = only_line(&text, "readonly REPO_DIR=\"${PWD}\"");
        assert!(to < source, "{script}");
        resolutions.push(lines[from - 1..to].join("\n"));
    }
    assert_eq!(resolutions[0], resolutions[1]);
}

#[test]
fn uninstall_refuses_a_copy_outside_its_repository() {
    // The uninstaller loads common.sh from the folder above its own. A
    // copy of it (or a link to it) elsewhere would load whatever sits
    // above that copy, so it refuses unless the file that runs is the
    // repository's own scripts/uninstall.sh and common.sh is there.
    let uninstall = read(UNINSTALL);
    let lines: Vec<&str> = uninstall.lines().collect();
    let check = only_line(&uninstall, "-ef ");
    assert_eq!(lines[check - 1], UNINSTALL_REPO_CHECK, "unconditional");
    assert!(only_line(&uninstall, "die() {") < check);
    // The running file, as an absolute path: BASH_SOURCE may be relative
    // to the folder the user was in, and the script has since changed to
    // the repository (cd sets OLDPWD to the folder it left).
    let repo = only_line(&uninstall, "readonly REPO_DIR=\"${PWD}\"");
    let which = only_line(&uninstall, "case \"${BASH_SOURCE[0]}\" in");
    assert_eq!(
        lines[which - 1..which + 3],
        [
            "case \"${BASH_SOURCE[0]}\" in",
            "  /*) running_script=\"${BASH_SOURCE[0]}\" ;;",
            "  *) running_script=\"${OLDPWD}/${BASH_SOURCE[0]}\" ;;",
            "esac",
        ]
    );
    assert!(repo < which && which + 3 < check);
    // Nothing runs between the check and the source line.
    let source = only_line(&uninstall, SOURCE_COMMON);
    assert!(check < source);
    assert!(
        lines[check..source - 1]
            .iter()
            .all(|line| code_of(line).trim().is_empty()),
        "{:?}",
        &lines[check..source - 1]
    );
}

/// The uninstaller's lines that find the repository and check that the
/// running file is its own `scripts/uninstall.sh`: from `script_path=`
/// to the check, with its `die` in front. Every command in them is a
/// shell builtin.
fn uninstall_location_block() -> String {
    let uninstall = read(UNINSTALL);
    let lines: Vec<&str> = uninstall.lines().collect();
    let from = only_line(&uninstall, "script_path=\"${BASH_SOURCE[0]}\"");
    let to = only_line(&uninstall, UNINSTALL_REPO_CHECK);
    let block = &lines[from - 1..to];
    for line in block {
        // A case pattern (`*/*)`) is text, not a command.
        let mut code = code_of(line);
        if code.trim_end().ends_with(";;")
            && let Some((_, rest)) = code.split_once(") ")
        {
            code = rest.to_owned();
        }
        assert!(!code.contains('/') && !code.contains("sudo"), "{line}");
        for command in code.split("&&").flat_map(|c| c.split("||")) {
            let command = command.trim().trim_end_matches(";;").trim();
            let Some(first) = command.split_whitespace().next() else {
                continue;
            };
            assert!(
                ["case", "esac", "cd", "readonly", "[", "die"].contains(&first)
                    || (first.ends_with('=')
                        && first[..first.len() - 1]
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c == '_')),
                "not a builtin: `{first}` in `{line}`"
            );
        }
    }
    format!(
        "set -euo pipefail\n{}{}\nprintf '%s\\n' \"${{REPO_DIR}}\"\n",
        function_text(&uninstall, "die"),
        block.join("\n")
    )
}

#[test]
fn uninstall_finds_its_repository_from_any_working_folder() {
    // Only the location block runs (builtins only), in a scratch
    // repository, never the whole script.
    let block = uninstall_location_block();
    let dir = scratch_dir("location");
    let make_repo = |root: &str, with_common: bool| {
        std::fs::create_dir_all(format!("{root}/scripts")).unwrap();
        std::fs::write(format!("{root}/scripts/uninstall.sh"), &block).unwrap();
        if with_common {
            std::fs::create_dir_all(format!("{root}/pkg/lib")).unwrap();
            std::fs::write(format!("{root}/pkg/lib/common.sh"), "").unwrap();
        }
    };
    let repo = format!("{dir}/repo");
    make_repo(&repo, true);
    let run = |cwd: &str, script: &str| {
        support::assert_not_root();
        let out = Command::new("/bin/bash")
            .arg(script)
            .current_dir(cwd)
            .env_clear()
            .output()
            .expect("run bash");
        ShellRun {
            code: out.status.code(),
            out: String::from_utf8_lossy(&out.stdout).into_owned(),
            err: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    };
    let absolute = format!("{repo}/scripts/uninstall.sh");
    for (cwd, script) in [
        (repo.clone(), "./scripts/uninstall.sh"),
        (format!("{repo}/scripts"), "./uninstall.sh"),
        (dir.clone(), absolute.as_str()),
    ] {
        let r = run(&cwd, script);
        assert_eq!(
            (r.code, r.out.as_str(), r.err.as_str()),
            (Some(0), format!("{repo}\n").as_str(), ""),
            "{cwd} {script}"
        );
    }

    // What it refuses: a link to it from a folder that is not a scripts/
    // folder beside pkg/lib/common.sh, and a copy in a scripts/ folder
    // with no common.sh beside it.
    let refusal = "ERROR: run this from the fseventsd-watchdog repository (scripts/uninstall.sh)\n";
    std::os::unix::fs::symlink(&absolute, format!("{dir}/link.sh")).unwrap();
    let bare = format!("{dir}/bare");
    make_repo(&bare, false);
    for (cwd, script) in [
        (dir.clone(), "./link.sh"),
        (bare.clone(), "./scripts/uninstall.sh"),
    ] {
        let r = run(&cwd, script);
        assert_eq!(
            (r.code, r.out.as_str(), r.err.as_str()),
            (Some(1), "", refusal),
            "{cwd} {script}"
        );
    }
    // What it does not refuse (the guarantee is only this much): a copy
    // in another scripts/ folder beside a pkg/lib/common.sh is that
    // folder's own, and loads that common.sh.
    let other = format!("{dir}/other");
    make_repo(&other, true);
    let r = run(&other, "./scripts/uninstall.sh");
    assert_eq!((r.code, r.out), (Some(0), format!("{other}\n")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn common_shellcheck_directives_are_pinned() {
    let common = read(COMMON);
    let lines: Vec<&str> = common.lines().collect();
    assert_eq!(
        lines[1],
        "# shellcheck disable=SC2154  # AS_ROOT, REFUSAL and AGAIN are set by the including script"
    );
    // The constants and globals sit in one top-level group.
    let groups: Vec<usize> = (0..lines.len()).filter(|&i| lines[i] == "{").collect();
    assert_eq!(groups.len(), 1, "one top-level group");
    let group = groups[0] + 1;
    assert_eq!(
        lines[group - 2],
        "# shellcheck disable=SC2034  # each including script uses a subset"
    );
    assert!(lines[group..].contains(&"}"));

    let defined = defined_functions(&common);
    let mut names: Vec<&str> = defined.iter().map(|(_, n)| n.as_str()).collect();
    names.sort_unstable();
    let mut expected = COMMON_FUNCTIONS.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected);
    for (line, name) in &defined {
        let called = defined
            .iter()
            .any(|(_, other)| other != name && calls(&function_body(&common, other), name));
        assert_eq!(
            lines[line - 2] == SC2329,
            !called,
            "{name}: the SC2329 directive is above it iff no other function calls it"
        );
    }
    // Some includers never read these flags.
    for (_, name) in &defined {
        let body = function_body(&common, name);
        let body_lines: Vec<&str> = body.lines().collect();
        for (i, line) in body_lines.iter().enumerate() {
            let flag = ["stopped", "saw_start", "old_removed"].iter().any(|flag| {
                line.trim_start()
                    .strip_prefix(flag)
                    .is_some_and(|rest| rest.starts_with('='))
            });
            if flag {
                assert!(i > 0, "{name}: {line}");
                assert_eq!(body_lines[i - 1].trim(), SC2034, "{name}: {line}");
            }
        }
    }
}

#[test]
fn common_defines_no_die_step_or_refusal() {
    // Each including script brings its own wording.
    let common = read(COMMON);
    for def in ["die() {", "step() {", "fail_closed() {"] {
        assert!(!common.lines().any(|line| line == def), "{def}");
    }
    for name in ["REFUSAL=", "AGAIN=", "AS_ROOT="] {
        assert!(!common.contains(name), "{name}");
    }
    for print in ["printf", "echo"] {
        assert!(code_lines_with(&common, print).is_empty(), "{print}");
    }
}

#[test]
fn common_root_commands_use_as_root() {
    let common = read(COMMON);
    let code_lines: Vec<&str> = common
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    // Every root command is immediately preceded by the prefix, wherever
    // it sits in the line.
    for token in [
        "/bin/launchctl bootout",
        "/bin/launchctl bootstrap",
        "/bin/rm",
        "/bin/mv",
        "/usr/bin/install",
        "/usr/sbin/pkgutil --forget",
    ] {
        let all: usize = code_lines.iter().map(|l| l.matches(token).count()).sum();
        let prefixed: usize = code_lines
            .iter()
            .map(|l| l.matches(&format!("{AS_ROOT}{token}")).count())
            .sum();
        assert_eq!(all, prefixed, "`{token}` without the prefix");
    }
    assert_eq!(only_line(&common, "/bin/launchctl bootstrap"), {
        let n = only_line(&common, BOOTSTRAP);
        assert_eq!(common.lines().nth(n - 1).unwrap().trim(), BOOTSTRAP);
        n
    });
    for n in lines_with(&common, "/usr/sbin/pkgutil --forget") {
        assert_eq!(
            common.lines().nth(n - 1).unwrap().trim(),
            "out=\"$(${AS_ROOT:+\"$AS_ROOT\"} /usr/sbin/pkgutil --forget \"${PKG_ID}\" 2>&1)\""
        );
    }
    // Reading the receipt database needs no root.
    for n in lines_with(&common, "/usr/sbin/pkgutil --pkg-info") {
        assert!(!common.lines().nth(n - 1).unwrap().contains("AS_ROOT"));
    }
    assert!(code_lines_with(&common, "sudo").is_empty());
    // Paths appear only through the constants.
    for (_, name) in defined_functions(&common) {
        for line in function_body(&common, &name).lines() {
            if line.trim_start().starts_with('#') {
                continue;
            }
            for path in ["/Library", "/usr/local", "/var"] {
                assert!(!line.contains(path), "{name}: {line}");
            }
        }
    }
}

/// The prelude for runs of `stop_job`: the plist path, a short wait and
/// the `print` statuses.
fn stop_prelude(statuses: &str, as_root: &str) -> String {
    format!(
        "readonly UNLOAD_WAIT_SECONDS=3\nreadonly PLIST_DST=\"${{FSW_PLIST}}\"\nstatuses=({statuses})\nAS_ROOT=\"{as_root}\"\n"
    )
}

/// The launchctl calls a run made, in order.
fn launchctl_calls(run: &ShellRun) -> Vec<&str> {
    run.out
        .lines()
        .filter(|line| line.starts_with("launchctl "))
        .collect()
}

#[test]
fn stop_job_boots_out_by_path_only_when_plist_planned() {
    let functions = &[
        "query_job",
        "job_loaded_or_die",
        "wait_until_unloaded",
        "die_not_unloaded",
        "planned",
        "stop_job",
    ];
    let print = "launchctl print system/test.label";
    // A plist that is a symlink: root would follow it if it booted out
    // by that path, so it is booted out by label even when planned.
    let dir = scratch_dir("stop-link");
    let link = format!("{dir}/link.plist");
    std::os::unix::fs::symlink(format!("{dir}/elsewhere.plist"), &link).unwrap();
    for as_root in ["", "fake_sudo"] {
        for defs in [INSTALL, UNINSTALL] {
            let run_with = |plist: &str, planned: &str, statuses: &str| {
                let prelude = stop_prelude(statuses, as_root);
                let spec = Harness {
                    defs_from: defs,
                    functions,
                    from: COMMON,
                    extra: &[],
                    prelude: &prelude,
                };
                // The paths go in the environment, so a `$` in a scratch
                // path is data, not something bash expands.
                let tail = "planned_files=\"${FSW_PLANNED}\"\nstop_job \"a\" \"b\" \"c\"\n\
                     printf '%s' \"${launchctl_log}\"\necho \"stopped=${stopped}\"";
                run_functions_env(
                    &spec,
                    tail,
                    &[("FSW_PLIST", plist), ("FSW_PLANNED", planned)],
                )
            };
            let run = |planned: &str, statuses: &str| {
                run_with("/nonexistent/test.plist", planned, statuses)
            };
            let r = run_with(&link, &format!(":{link}:"), "0 0 113");
            assert_eq!(r.code, Some(0), "{r:?}");
            assert_eq!(
                launchctl_calls(&r),
                [print, print, "launchctl bootout system/test.label", print],
                "{r:?}"
            );
            assert!(r.out.ends_with("stopped=1\n"), "{r:?}");
            // The plist was planned (its folders passed the check).
            let r = run(":/nonexistent/test.plist:", "0 113");
            assert_eq!(r.code, Some(0), "{r:?}");
            assert_eq!(
                launchctl_calls(&r),
                [
                    print,
                    "launchctl bootout system /nonexistent/test.plist",
                    print,
                    print
                ],
                "{r:?}"
            );
            assert!(r.out.ends_with("stopped=1\n"), "{r:?}");
            // Not planned: only by label.
            let r = run(":", "0 0 113");
            assert_eq!(r.code, Some(0), "{r:?}");
            assert_eq!(
                launchctl_calls(&r),
                [print, print, "launchctl bootout system/test.label", print],
                "{r:?}"
            );
            assert!(r.out.ends_with("stopped=1\n"), "{r:?}");
            // Not loaded: nothing is stopped.
            let r = run(":/nonexistent/test.plist:", "113");
            assert_eq!(launchctl_calls(&r), [print], "{r:?}");
            assert!(r.out.ends_with("stopped=0\n"), "{r:?}");
            // In the source form every bootout goes through sudo.
            if as_root == "fake_sudo" {
                let r = run(":/nonexistent/test.plist:", "0 0 113");
                assert!(
                    r.err
                        .contains("sudo fake_launchctl bootout system /nonexistent/test.plist\n"),
                    "{r:?}"
                );
                assert!(
                    r.err
                        .contains("sudo fake_launchctl bootout system/test.label\n"),
                    "{r:?}"
                );
            }
            // A wait that gives up stops with the third sentence.
            let r = run(":", "0");
            assert_eq!(r.code, Some(1), "{r:?}");
            assert!(
                r.err
                    .ends_with("ERROR: the watchdog is still loaded after 3 s; c\n"),
                "{r:?}"
            );
            assert!(!r.out.contains("stopped="), "{r:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn install_sudo_only_after_build() {
    let install = read(INSTALL);
    let lines: Vec<&str> = install.lines().collect();
    let build = build_line(&install);
    let sudo = code_lines_with(&install, "sudo");
    assert!(!sudo.is_empty(), "the installer must use sudo");
    // The only sudo before the build is the one that forgets a saved
    // password. It runs nothing as root.
    let before: Vec<usize> = sudo.iter().copied().filter(|&n| n < build).collect();
    assert_eq!(before.len(), 1, "sudo lines before the build: {before:?}");
    assert_eq!(lines[before[0] - 1], DROP_SUDO_TICKET);
    let first_root = first_root_sudo(&install);
    assert!(
        first_root > build,
        "first sudo as root (line {first_root}) must come after the build (line {build})"
    );
    // Every use is the absolute path.
    assert_eq!(sudo, code_lines_with(&install, "/usr/bin/sudo "));
    // The build itself never runs under sudo.
    assert!(!code_of(lines[build - 1]).contains("sudo"));
    // The shared sequences that run root commands (through AS_ROOT, which
    // is sudo here) are called only after the password was asked for.
    let password = only_line(&install, "/usr/bin/sudo -v");
    for name in [
        "stop_job",
        "start_job_and_wait_for_start_line",
        "plan_removal",
    ] {
        let found = call_lines(&install, name);
        assert!(!found.is_empty(), "{name}");
        for n in found {
            assert!(n > build && n > password, "{name} at line {n}");
        }
    }
}

#[test]
fn install_forgets_a_saved_sudo_password_before_the_build() {
    // A saved password (sudo keeps one for a few minutes) would let
    // anything the build runs become root without asking.
    let install = read(INSTALL);
    let lines: Vec<&str> = install.lines().collect();
    let drop = only_line(&install, DROP_SUDO_TICKET);
    assert_eq!(lines[drop - 1], DROP_SUDO_TICKET, "exactly this, alone");
    let build = build_line(&install);
    assert!(
        drop < build,
        "sudo -k (line {drop}) must come before the build"
    );
    // No command that could save a password again sits in between: the
    // password is first asked for after the build.
    assert_eq!(
        first_root_sudo(&install),
        only_line(&install, "/usr/bin/sudo -v")
    );
    assert!(only_line(&install, "/usr/bin/sudo -v") > build);
    // It is announced like every other sudo line.
    assert!(
        lines[drop - 2].trim_start().starts_with("step \""),
        "{}",
        lines[drop - 2]
    );
    assert!(lines[drop - 2].contains("sudo -k"));
    // And it comes after the guards, so a refused run changes nothing.
    assert!(code_lines_with(&install, "-eq 0 ]")[0] < drop);
    assert!(code_lines_with(&install, "[ -t 0 ]")[0] < drop);
}

#[test]
fn install_never_installs_a_stale_build() {
    let install = read(INSTALL);
    let lines: Vec<&str> = install.lines().collect();
    let build = build_line(&install);

    // BUILT is where cargo writes for the host with these flags ...
    only_line(
        &install,
        "readonly BUILT=\"${REPO_DIR}/target/release/fseventsd-watchdog\"",
    );
    assert!(lines[build - 1].contains("--target-dir \"${REPO_DIR}/target\""));
    assert!(lines[build - 1].contains("--locked"));
    assert!(
        !lines[build - 1].contains("--target "),
        "no explicit target: BUILT is the host path"
    );
    // ... and the environment cannot send the build somewhere else.
    let unset = only_line(&install, "unset CARGO_BUILD_TARGET");
    assert_eq!(lines[unset - 1], "unset CARGO_BUILD_TARGET");
    assert!(unset < build);

    // The previous output is removed first, as the user, so a file at
    // BUILT after the build was made by this build.
    let remove = only_line(&install, "/bin/rm -f \"${BUILT}\"");
    assert!(
        lines[remove - 1].starts_with("/bin/rm -f \"${BUILT}\" || die \""),
        "{}",
        lines[remove - 1]
    );
    assert!(!lines[remove - 1].contains("sudo"));
    assert!(remove < build);
    assert!(
        (remove..build).all(|n| !code_of(lines[n - 1]).contains("exit")
            && !lines[n - 1].trim_start().starts_with("if ")),
        "nothing may skip the build after the old output is removed"
    );

    // After the build a missing output is refused, and the message
    // names the likely cause.
    let missing = only_line(&install, "die \"the build did not produce ${BUILT}");
    assert!(missing > build);
    assert!(
        lines[missing - 1].contains("build.target"),
        "{}",
        lines[missing - 1]
    );
    assert!(
        lines[missing - 2].contains("! -e \"${BUILT}\"")
            && lines[missing - 2].contains("! -L \"${BUILT}\""),
        "{}",
        lines[missing - 2]
    );
    // The built file is run and copied only after that check.
    let version = only_line(&install, "\"${BUILT}\" --version");
    let copy = only_line(&install, "\"${BUILT}\" \"${BIN_TMP}\"");
    assert!(missing < version && version < copy);
    // Nothing else can put a file at BUILT: no copy, move or link.
    for tool in ["/bin/cp", "/bin/ln", "ln "] {
        assert!(code_lines_with(&install, tool).is_empty(), "{tool}");
    }
}

#[test]
fn install_refuses_symlinked_sources() {
    // Root copies two files out of the user's repository. It must not
    // follow a link there.
    let install = read(INSTALL);
    let common = read(COMMON);
    let lines: Vec<&str> = install.lines().collect();
    let body = function_body(&common, "require_plain_file");
    let link = body
        .find("if [ -L \"${path}\" ]; then")
        .expect("symlink check");
    let plain = body
        .find("if [ ! -f \"${path}\" ]; then")
        .expect("file check");
    assert!(link < plain, "the symlink check comes first");
    assert_eq!(
        body.matches("die \"").count(),
        2,
        "each check refuses:\n{body}"
    );
    assert!(body[link..plain].contains("die \"${path} is a symlink"));
    assert!(body[plain..].contains("die \"${path} is missing or is not an ordinary file"));

    let first_root = first_root_sudo(&install);
    for (source, copy) in [
        (
            "${BUILT}",
            "/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0755 \"${BUILT}\" \"${BIN_TMP}\"",
        ),
        (
            "${PLIST_SRC}",
            "/usr/bin/sudo /usr/bin/install -o root -g wheel -m 0644 \"${PLIST_SRC}\" \"${PLIST_TMP}\"",
        ),
    ] {
        let checks = lines_with(&install, &format!("require_plain_file \"{source}\""));
        assert_eq!(
            checks.len(),
            2,
            "{source}: early, and right before the copy"
        );
        // Early: before the password is asked for and anything changes.
        assert!(checks[0] < first_root, "{source}");
        // Right before the copy: the line directly above it.
        let copy_line = only_line(&install, copy);
        assert_eq!(checks[1] + 1, copy_line, "{source}");
        for n in &checks {
            assert_eq!(
                lines[n - 1],
                format!("require_plain_file \"{source}\""),
                "unconditional"
            );
        }
    }
    // These (and the assembled helper, see
    // install_assembles_and_installs_the_helper) are the only files root
    // reads from the repository.
    for line in code_lines_with(&install, "/usr/bin/sudo ") {
        let text = lines[line - 1];
        if text.contains("${BUILT}")
            || text.contains("${HELPER_BUILT}")
            || text.contains("${PLIST_SRC}")
            || text.contains("${REPO_DIR}")
        {
            assert!(text.contains("/usr/bin/install -o root -g wheel"), "{text}");
        }
    }
}

#[test]
fn install_marks_the_change_before_stopping_the_old_job() {
    // Control-C during the wait for the old job (up to 70 s) must still
    // end with a plain statement of whether a watchdog is running.
    let install = read(INSTALL);
    let common = read(COMMON);
    let lines: Vec<&str> = install.lines().collect();
    let changing = only_line(&install, "changing=1");
    assert_eq!(lines[changing - 1], "changing=1", "unconditional");
    // The stop sequence: by path, then by label, then the wait.
    let stop = function_body(&common, "stop_job");
    let by_path = body_line(&stop, BOOTOUT_BY_PATH);
    let by_label = body_line(&stop, BOOTOUT_BY_LABEL);
    let wait = body_line(&stop, "wait_until_unloaded || die_not_unloaded \"${3}\"");
    assert!(by_path < by_label && by_label < wait);
    // It is called on the line right after the mark.
    let call = only_line(&install, "stop_job \"");
    assert_eq!(call, changing + 1);
    assert_eq!(lines[call - 1], INSTALL_STOP);
    // It is cleared only once the new job is started and its start line
    // waited for.
    let start = only_line(&install, "start_job_and_wait_for_start_line");
    assert_eq!(lines[start - 1], INSTALL_START);
    let cleared = lines_with(&install, "changing=0");
    assert_eq!(cleared.len(), 2, "the initial value, and after the start");
    assert!(cleared[0] < changing);
    assert_eq!(cleared[1], start + 1);
    assert_eq!(lines[cleared[1] - 1], "changing=0");

    // The exit handler asks launchd, and says what is true either way.
    let body = function_body(&install, "on_exit");
    // (Three answers: see `install_exit_handler_never_guesses_and_never_dies`
    // for the third, "could not tell".)
    let asked = body.find("    query_job\n").expect("asks launchd");
    let if_loaded = body[asked..].find("      loaded)").expect("loaded") + asked;
    let if_absent = body[if_loaded..].find("      absent)").expect("absent") + if_loaded;
    let otherwise = body[if_absent..].find("      *)").expect("unknown") + if_absent;
    let loaded = &body[if_loaded..if_absent];
    let unloaded = &body[if_absent..otherwise];
    assert!(!body[otherwise..].contains("NOT running"), "{body}");
    assert!(
        loaded.contains("still has a watchdog job loaded"),
        "{loaded}"
    );
    // It suggests a way to check: the health check if the program is
    // there, otherwise launchd (see
    // `install_exit_handler_suggests_a_check_that_is_there`).
    assert!(loaded.contains("\"${look}\""), "{loaded}");
    assert!(
        body[..asked].contains("      look=\"sudo ${BIN_DST} --check\"\n"),
        "{body}"
    );
    assert!(!loaded.contains("NOT running"), "{loaded}");
    assert!(
        unloaded.contains("The watchdog is NOT running."),
        "{unloaded}"
    );
    assert!(body.contains("[ \"${code}\" -ne 0 ] && [ \"${changing}\" -eq 1 ]"));
}

#[test]
fn install_final_error_names_the_actual_cause() {
    let install = read(INSTALL);
    let lines: Vec<&str> = install.lines().collect();
    let outer = only_line(
        &install,
        "if [ \"${check_ok}\" -ne 1 ] || [ \"${saw_start}\" -ne 1 ]; then",
    );
    let inner = only_line(&install, "  if [ \"${check_ok}\" -ne 1 ]; then");
    assert_eq!(inner, outer + 1);
    let tail = &lines[inner..];
    let other = tail.iter().position(|l| *l == "  else").expect("else");
    let end = tail.iter().position(|l| *l == "  fi").expect("fi");
    assert!(other < end);
    let check_failed = tail[..other].join("\n");
    let no_start_line = tail[other..end].join("\n");
    // A failed health check: its FAIL lines are on the screen.
    assert!(
        check_failed.contains("lines marked FAIL above"),
        "{check_failed}"
    );
    // A passed health check has no FAIL lines to point at.
    assert!(!no_start_line.contains("FAIL"), "{no_start_line}");
    assert!(
        no_start_line.contains("the health check passed"),
        "{no_start_line}"
    );
    assert!(no_start_line.contains("no start line"), "{no_start_line}");
    assert!(no_start_line.contains("\"${LOG_FILE}\""), "{no_start_line}");
    assert!(
        no_start_line.contains("\"${START_WAIT_SECONDS}\""),
        "{no_start_line}"
    );
    // Both end in exit 1.
    assert_eq!(lines[inner + end + 1].trim(), "exit 1");
    only_line(&install, "lines marked FAIL above");
}

#[test]
fn install_has_euid_and_tty_guards() {
    for script in [INSTALL, UNINSTALL] {
        let text = read(script);
        let first_sudo = code_lines_with(&text, "sudo")[0];
        // Both guards come before common.sh is loaded.
        let source = only_line(&text, SOURCE_COMMON);
        let limit = if script == INSTALL {
            build_line(&text).min(first_sudo).min(source)
        } else {
            first_sudo.min(source)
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

/// The common.sh functions that run a root command (through `AS_ROOT`),
/// and every function that calls one of them, directly or not.
fn rooted_functions(common: &str) -> Vec<String> {
    let defined = defined_functions(common);
    let mut rooted: Vec<String> = defined
        .iter()
        .filter(|(_, name)| function_body(common, name).contains(AS_ROOT))
        .map(|(_, name)| name.clone())
        .collect();
    for name in ["stop_job", "remove_old_location"] {
        assert!(rooted.contains(&name.to_owned()), "{rooted:?}");
    }
    loop {
        let more: Vec<String> = defined
            .iter()
            .map(|(_, name)| name.clone())
            .filter(|name| {
                !rooted.contains(name)
                    && rooted
                        .iter()
                        .any(|r| calls(&function_body(common, name), r))
            })
            .collect();
        if more.is_empty() {
            break;
        }
        rooted.extend(more);
    }
    rooted
}

#[test]
fn install_refuses_directories_others_can_write() {
    let install = read(INSTALL);
    let common = read(COMMON);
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
        only_line(&common, needle);
    }
    // A mode that is not three octal digits is refused, not skipped.
    let shape = only_line(&common, "[0-7][0-7][0-7]) ;;");
    assert!(common.lines().nth(shape).unwrap().contains("*) die"));

    // Both install directories and every parent are checked before the
    // first sudo: the ones that always exist in one loop, and the
    // binary's folder (which an older Mac may not have) right after it,
    // when it is there. Nothing under /usr is checked or created any more.
    let lines: Vec<&str> = install.lines().collect();
    let first_sudo = first_root_sudo(&install);
    let loop_line = "for dir in \"/\" \"/Library\" \"${PLIST_DIR}\"; do";
    let parents = only_line(&install, loop_line);
    assert_eq!(lines[parents - 1], loop_line);
    assert!(parents < first_sudo);
    assert_eq!(lines[parents], "  require_root_only_dir \"${dir}\"");
    assert!(
        !install.contains("USR_LOCAL"),
        "the /usr/local logic is gone"
    );
    assert!(
        !install.contains("\"/usr\""),
        "/usr is not an install folder"
    );
    assert!(!install.contains("/usr/local"), "nothing under /usr/local");

    // The binary's directory may have to be created first, so it is
    // checked (again) after that and before anything is written to it.
    let checks = lines_with(&install, "require_root_only_dir \"${BIN_DIR}\"");
    assert_eq!(checks.len(), 2, "before sudo when present, and after mkdir");
    assert!(parents < checks[0] && checks[0] < first_sudo);
    assert_eq!(
        lines[checks[0] - 2],
        "if [ -e \"${BIN_DIR}\" ] || [ -L \"${BIN_DIR}\" ]; then",
        "a symlink there is checked (and refused), not taken for missing"
    );
    // A missing folder is created by root, root:wheel 1755 (macOS's own
    // mode for it), only after / and /Library passed the check, and is
    // then checked like one that was already there.
    let created = only_line(
        &install,
        "/usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 1755 \"${BIN_DIR}\"",
    );
    assert_eq!(lines[created - 3], "if [ ! -e \"${BIN_DIR}\" ]; then");
    assert!(parents < created && first_sudo < created);
    assert!(created < checks[1]);
    assert_eq!(
        lines[checks[1] - 1],
        "require_root_only_dir \"${BIN_DIR}\"",
        "the check after creating is unconditional"
    );

    // Nothing is stopped or written before the last check.
    let last_check = checks[1];
    for effect in [
        "bootout",
        "bootstrap",
        "/bin/mv",
        "/bin/rm",
        "\"${BUILT}\" \"${BIN_TMP}\"",
        "\"${HELPER_BUILT}\" \"${HELPER_TMP}\"",
        "stop_job \"",
        "start_job_and_wait_for_start_line",
        "remove_old_location",
    ] {
        for line in lines_with(&install, effect) {
            let text = install.lines().nth(line - 1).unwrap();
            if text.contains("step \"") {
                continue;
            }
            // The one exception: before building, the installer removes
            // its own previous build output, as the user, inside the
            // repository (see install_never_installs_a_stale_build).
            if text.starts_with("/bin/rm -f \"${BUILT}\" || die \"") {
                continue;
            }
            assert!(
                line > last_check,
                "`{effect}` (line {line}) must come after the directory checks"
            );
        }
    }
    // common.sh's root commands sit in function bodies, so their place
    // in common.sh says nothing; what counts is where the installer
    // calls those functions (or a function that calls them).
    for name in &rooted_functions(&common) {
        for line in call_lines(&install, name) {
            assert!(
                line > last_check,
                "`{name}` (line {line}) must come after the directory checks"
            );
        }
    }
}

#[test]
fn install_refuses_odd_destinations() {
    // An existing destination that is a symlink or a directory would
    // make `mv` do something other than replace a file.
    let install = read(INSTALL);
    only_line(&read(COMMON), "require_file_or_absent() {");
    let first_sudo = first_root_sudo(&install);
    for dest in ["${BIN_DST}", "${PLIST_DST}", "${HELPER_DST}"] {
        let line = only_line(&install, &format!("require_file_or_absent \"{dest}\""));
        assert!(line < first_sudo);
    }
}

#[test]
fn install_stops_the_old_job_by_plist_path() {
    let install = read(INSTALL);
    let stop = function_body(&read(COMMON), "stop_job");
    let lines: Vec<&str> = stop.lines().collect();
    // By path only when the plist was planned: its folders passed the
    // root-only check.
    let by_path = body_line(&stop, BOOTOUT_BY_PATH);
    assert_eq!(lines[by_path].trim(), BOOTOUT_BY_PATH);
    // And only if the plist is not a symlink, which root would follow.
    assert_eq!(
        lines[by_path - 1].trim(),
        "if planned \"${PLIST_DST}\" && [ ! -L \"${PLIST_DST}\" ]; then"
    );
    // The fallback by label exists only for a job whose plist is gone
    // or was loaded from somewhere else, and comes after the path form.
    let by_label = body_line(&stop, BOOTOUT_BY_LABEL);
    assert_eq!(lines[by_label].trim(), BOOTOUT_BY_LABEL);
    assert!(by_path < by_label);
    // It waits until launchd no longer knows the job before replacing files.
    let wait = body_line(&stop, "wait_until_unloaded || die");
    assert!(by_label < wait);
    let plan = only_line(&install, "plan_removal \"${PLIST_DST}\"");
    let call = only_line(&install, "stop_job \"");
    let copy = only_line(&install, "\"${BUILT}\" \"${BIN_TMP}\"");
    assert!(plan < call && call < copy);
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
    // lines are the ones above plus the creation of the binary's folder,
    // which may be missing.
    let made_dir = only_line(
        &install,
        "/usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 1755 \"${BIN_DIR}\"",
    );
    let helper_copy = only_line(&install, HELPER_COPY);
    assert_eq!(
        code_lines_with(&install, "/usr/bin/install "),
        [made_dir, copy, helper_copy, plist_copy]
    );
    assert_eq!(code_lines_with(&install, "/bin/mv ").len(), 3);
    assert!(code_lines_with(&install, "/bin/cp ").is_empty());
    assert!(code_lines_with(&install, "chmod").is_empty());
    assert!(code_lines_with(&install, "chown").is_empty());

    // The job is started from the installed plist, after both renames.
    let start = only_line(&install, "start_job_and_wait_for_start_line");
    assert!(plist_rename < start);
}

#[test]
fn install_assembles_and_installs_the_helper() {
    let install = read(INSTALL);
    let lines: Vec<&str> = install.lines().collect();
    let build = build_line(&install);
    let first_root = first_root_sudo(&install);

    // Assembled as the user, after the build and before any root
    // command, into the repository's own target folder.
    only_line(&install, HELPER_BUILT);
    let mkdir = only_line(&install, HELPER_MKDIR);
    assert_eq!(lines[mkdir - 1], HELPER_MKDIR, "unconditional, as the user");
    let assemble = only_line(&install, "/scripts/assemble.sh\"");
    assert_eq!(lines[assemble - 1], HELPER_ASSEMBLE, "unconditional");
    assert_eq!(mkdir + 1, assemble, "the folder is made right before");
    assert!(build < assemble && assemble < first_root);

    // Checked twice, as the binary is: right after assembling (before
    // the password is asked for), and on the line before root copies it.
    let checks = lines_with(&install, HELPER_CHECK);
    assert_eq!(checks.len(), 2, "{checks:?}");
    for n in &checks {
        assert_eq!(lines[n - 1], HELPER_CHECK, "unconditional");
    }
    assert!(assemble < checks[0] && checks[0] < first_root);
    let copy = only_line(&install, HELPER_COPY);
    assert_eq!(lines[copy - 1], HELPER_COPY);
    assert_eq!(checks[1] + 1, copy, "checked right before the copy");

    // Temp name, then a rename, as for the binary: after the binary and
    // before the plist.
    let rename = only_line(&install, HELPER_RENAME);
    assert_eq!(lines[rename - 1], HELPER_RENAME);
    assert_eq!(copy + 1, rename);
    let bin_rename = only_line(
        &install,
        "/usr/bin/sudo /bin/mv -f \"${BIN_TMP}\" \"${BIN_DST}\"",
    );
    let plist_copy = only_line(&install, "\"${PLIST_SRC}\" \"${PLIST_TMP}\"");
    assert!(bin_rename < checks[1] && rename < plist_copy);

    // A stale temp name from an interrupted install is cleared first,
    // with the other two, in the one root rm.
    let temps = only_line(&install, "/bin/rm -f \"${BIN_TMP}\"");
    assert_eq!(lines[temps - 1], INSTALL_TEMPS_RM);
    assert!(temps < checks[1]);

    // A symlink or a folder at the destination is refused before the
    // password is asked for (see install_refuses_odd_destinations), and
    // the summary names the helper first.
    only_line(&install, "require_file_or_absent \"${HELPER_DST}\"");
    only_line(
        &install,
        "printf 'Uninstall:    sudo %s   (or %s/scripts/uninstall.sh)\\n' \"${HELPER_DST}\" \"${REPO_DIR}\"",
    );
}

#[test]
fn install_says_plainly_when_the_watchdog_is_not_running() {
    let install = read(INSTALL);
    let common = read(COMMON);
    // A failed bootstrap makes the start sequence fail ...
    let bootstrap = only_line(&common, BOOTSTRAP);
    let lines: Vec<&str> = common.lines().collect();
    assert_eq!(lines[bootstrap - 1].trim(), BOOTSTRAP);
    assert_eq!(lines[bootstrap].trim(), "return 1");
    assert!(
        function_body(&common, "start_job_and_wait_for_start_line").contains(BOOTSTRAP),
        "in the start sequence"
    );
    // ... which ends the script with an error ...
    let call = only_line(&install, "start_job_and_wait_for_start_line");
    assert_eq!(install.lines().nth(call - 1), Some(INSTALL_START));
    // ... and the exit handler adds the plain statement.
    only_line(&install, "trap on_exit EXIT");
    only_line(&install, "The watchdog is NOT running.");
}

#[test]
fn install_runs_check_by_full_path_and_fails_with_it() {
    let install = read(INSTALL);
    let common = read(COMMON);
    let start = function_body(&common, "start_job_and_wait_for_start_line");
    let bootstrap = body_line(&start, BOOTSTRAP);
    let wait = body_line(&start, "index($0, \" start \")");
    assert!(bootstrap < wait);
    let call = only_line(&install, "start_job_and_wait_for_start_line");
    let check = only_line(&install, "if /usr/bin/sudo \"${BIN_DST}\" --check; then");
    assert!(call < check);
    // The readiness wait is ten one-second tries.
    only_line(&common, "readonly START_WAIT_SECONDS=10");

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
        "'Uninstall:    sudo %s   (or %s/scripts/uninstall.sh)\\n' \"${HELPER_DST}\" \"${REPO_DIR}\"",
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
    // In common.sh, every root command has a `step` earlier in the same
    // function, with no exemptions.
    let common = read(COMMON);
    for (_, name) in defined_functions(&common) {
        let body = function_body(&common, &name);
        let body_lines: Vec<&str> = body.lines().collect();
        for (i, line) in body_lines.iter().enumerate() {
            if line.trim_start().starts_with('#') || !line.contains(AS_ROOT) {
                continue;
            }
            assert!(
                body_lines[..i]
                    .iter()
                    .any(|l| l.trim_start().starts_with("step \"")),
                "{name}: `{line}` has no `step` before it"
            );
        }
    }
}

/// The files the uninstaller removes, as its two lists name them.
/// The helper comes last, as in the helper's own list.
const UNINSTALL_FILES: &str = "\"${BIN_DST}\" \"${PLIST_DST}\" \"${BIN_TMP}\" \"${PLIST_TMP}\" \"${HELPER_TMP}\" \"${HELPER_DST}\"";

#[test]
fn uninstall_removes_binary_and_plist_and_keeps_log() {
    let uninstall = read(UNINSTALL);
    let common = read(COMMON);
    // Stops the job by plist path first, then waits.
    let stop = function_body(&common, "stop_job");
    let by_path = body_line(&stop, BOOTOUT_BY_PATH);
    let wait = body_line(&stop, "wait_until_unloaded || die");
    assert!(by_path < wait);
    let call = only_line(&uninstall, "stop_job \"");
    let removal = only_line(&uninstall, "/usr/bin/sudo /bin/rm -f \"${path}\"");
    assert!(call < removal);

    // One loop removes exactly these files, and nothing else is
    // removed: there is one `rm` in the whole script, no `rmdir`, and
    // nothing recursive.
    let lines: Vec<&str> = uninstall.lines().collect();
    let list = only_line(&uninstall, &format!("for path in {UNINSTALL_FILES}; do"));
    assert!(call < list && list < removal);
    assert_eq!(code_lines_with(&uninstall, "/bin/rm "), [removal]);
    for text in [&uninstall, &common] {
        assert_eq!(code_lines_with(text, "rmdir"), Vec::<usize>::new());
        assert!(!text.contains("rm -r"), "no recursive removal");
        assert!(!text.contains("rm -fr"), "no recursive removal");
        assert!(!text.contains("rm -R"), "no recursive removal");
    }
    for line in uninstall.lines() {
        if line.contains("for path in")
            || line.contains("plan_removal \"")
            || code_of(line).contains("/bin/rm")
        {
            assert!(!line.contains("LOG_FILE"), "the log must be kept: {line}");
        }
    }
    // It says where the kept log is.
    only_line(&uninstall, "printf 'Kept the log: %s\\n' \"${LOG_FILE}\"");

    // Idempotent: a path that is not there is skipped (dangling
    // symlinks count as there), and the job is only stopped when
    // launchd knows it.
    only_line(&common, "[ -e \"${1}\" ] || [ -L \"${1}\" ]");
    let exists = "if path_exists \"${path}\"; then";
    let planned_exists = only_line(&common, exists);
    assert!(function_body(&common, "plan_removal").contains(exists));
    assert!(planned_exists > only_line(&common, "plan_removal() {"));
    let verify = only_line(&uninstall, exists);
    assert!(removal < verify);
    let loaded = stop
        .lines()
        .position(|line| line.contains("if job_loaded_or_die \""))
        .expect("asks launchd first");
    assert!(loaded < by_path);
    // It verifies the result instead of assuming it.
    let still = only_line(&uninstall, "die \"${path} is still there\"");
    assert_eq!(still, verify + 1);
    assert_eq!(lines.last().copied(), Some("exit 0"));
}

#[test]
fn uninstall_never_touches_the_lock() {
    // A watchdog started by hand holds the lock file open. If the
    // uninstaller unlinked it, the next install would lock a new file
    // at the same path and two watchdogs would run. So the lock file
    // and its folder stay; macOS clears /var/run at boot, and an empty
    // lock file does not stop the next install from taking the lock.
    let uninstall = read(UNINSTALL);
    let common = read(COMMON);
    for text in [&uninstall, &common] {
        for gone in ["LOCK_FILE", "root_path_exists", "rmdir"] {
            assert!(!text.contains(gone), "`{gone}` must be gone");
        }
    }
    // The lock folder is named in three places only: its constant (in
    // common.sh), the question whether it is there, and the line that
    // says it is kept. None of them runs anything as root.
    let lock_lines = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|l| l.contains("LOCK_DIR"))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        lock_lines(&common),
        ["readonly LOCK_DIR=\"/var/run/fseventsd-watchdog\""]
    );
    assert_eq!(
        lock_lines(&uninstall),
        [
            "  if path_exists \"${LOCK_DIR}\"; then",
            "    printf 'Kept the lock folder: %s\\n' \"${LOCK_DIR}\"",
        ]
    );
    // Nothing under /var/run is ever handed to a command: the only
    // mention outside comments is that constant.
    for (name, text) in [(UNINSTALL, &uninstall), (COMMON, &common)] {
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with('#') || line.starts_with("readonly LOCK_DIR=") {
                continue;
            }
            assert!(!line.contains("/var/run"), "{name}:{}: {line}", i + 1);
        }
    }
    // The kept folder is reported after the removals, next to the log.
    let lines: Vec<&str> = uninstall.lines().collect();
    let removal = only_line(&uninstall, "/usr/bin/sudo /bin/rm -f \"${path}\"");
    let kept = only_line(&uninstall, "printf 'Kept the lock folder: %s\\n'");
    assert!(removal < kept);
    // The summary says why it is kept and that it is harmless.
    let said = lines[kept..kept + 3].join("\n");
    assert!(said.contains("clears it"), "{said}");
    assert!(said.contains("installing again"), "{said}");

    // The README says the same.
    let readme = read(README);
    assert!(readme.contains("leaves the lock folder"), "README");
    assert!(
        !readme.contains("the launchd job file and the lock folder. It keeps"),
        "README must not say the lock folder is removed"
    );
}

// ---- Folders are checked before root deletes anything in them ----------
//
// `sudo rm <path>` resolves every folder in the path as root. If someone
// else can change one of those folders, they can point the path at
// another file. So the uninstaller applies the installer's check (a
// real directory, owned by root, not writable by group or others, no
// ACL entry that allows anything) to every folder above each file it
// is about to remove, before it stops or removes anything.

/// The functions of the folder check, in the order they are defined.
const DIR_FUNCTIONS: &[&str] = &[
    "path_exists",
    "require_root_only_dir",
    "require_root_only_parents",
    "plan_removal",
    "planned",
];

/// Runs `tail` in a fresh bash that has the uninstaller's `die` and
/// `REFUSAL` and common.sh's folder-check functions defined, with
/// `/usr/bin/stat` and `/bin/ls` replaced by fakes. The fakes describe
/// every folder as `0 755 Directory` with no ACL, except `odd`. Each
/// fake `stat` call is noted on stderr as `stat <path>`.
fn run_dir_functions(odd: Option<&OddDir<'_>>, tail: &str) -> ShellRun {
    let prelude = odd_dir_prelude(odd);
    let spec = Harness {
        defs_from: UNINSTALL,
        functions: DIR_FUNCTIONS,
        from: COMMON,
        extra: &[],
        prelude: &prelude,
    };
    run_functions(&spec, tail)
}

/// The folders the fake `stat` was asked about, in order.
fn stat_calls(run: &ShellRun) -> Vec<&str> {
    run.err
        .lines()
        .filter_map(|line| line.strip_prefix("stat "))
        .collect()
}

const CHECK_BINARY: &str =
    "require_root_only_parents \"/Library/PrivilegedHelperTools/fseventsd-watchdog\"\necho after";

#[test]
fn uninstall_checks_every_folder_above_a_file_from_the_root_down() {
    let run = run_dir_functions(None, CHECK_BINARY);
    assert_eq!(
        (run.code, run.out.as_str()),
        (Some(0), "after\n"),
        "{run:?}"
    );
    assert_eq!(
        stat_calls(&run),
        ["/", "/Library", "/Library/PrivilegedHelperTools"]
    );

    let plist = "require_root_only_parents \"/Library/LaunchDaemons/x.plist\"\necho after";
    let run = run_dir_functions(None, plist);
    assert_eq!(
        (run.code, run.out.as_str()),
        (Some(0), "after\n"),
        "{run:?}"
    );
    assert_eq!(
        stat_calls(&run),
        ["/", "/Library", "/Library/LaunchDaemons"]
    );
}

#[test]
fn uninstall_refuses_each_kind_of_folder_others_could_change() {
    let uninstall = read(UNINSTALL);
    let refusal = constant(&uninstall, "REFUSAL");
    assert_eq!(refusal, "nothing was stopped or removed");
    let acl = Some(" 0: user:someone allow add_file,add_subdirectory");
    // (what is wrong, stat output, ACL line, the words of the refusal)
    let cases: &[(&str, Option<&str>, Option<&str>, &str)] = &[
        (
            "a symlink",
            Some("0 755 Symbolic Link"),
            None,
            "is not a plain directory (it is: Symbolic Link)",
        ),
        (
            "an ordinary file",
            Some("0 644 Regular File"),
            None,
            "is not a plain directory (it is: Regular File)",
        ),
        (
            "owned by a user",
            Some("501 755 Directory"),
            None,
            "is not owned by root (owner uid 501)",
        ),
        (
            "group-writable",
            Some("0 775 Directory"),
            None,
            "is writable by its group or by everyone (mode 775)",
        ),
        (
            "world-writable",
            Some("0 757 Directory"),
            None,
            "is writable by its group or by everyone (mode 757)",
        ),
        (
            "a mode that is not three digits",
            Some("0 1777 Directory"),
            None,
            "cannot read the permissions of",
        ),
        (
            "an ACL entry that allows",
            Some("0 755 Directory"),
            acl,
            "has an access-control entry that allows other users in",
        ),
        ("cannot be inspected", None, None, "cannot inspect"),
    ];
    // Wherever in the path the odd folder is: the top, the middle, or
    // the folder the file is in.
    let chain = ["/", "/Library", "/Library/PrivilegedHelperTools"];
    for (depth, path) in chain.iter().enumerate() {
        for (name, stat, acl, words) in cases {
            let odd = OddDir {
                path,
                stat: *stat,
                acl: *acl,
            };
            let run = run_dir_functions(Some(&odd), CHECK_BINARY);
            let what = format!("{path} {name}: {run:?}");
            assert_eq!(run.code, Some(1), "{what}");
            assert_eq!(run.out, "", "nothing after the refusal may run: {what}");
            let error = run
                .err
                .lines()
                .find(|line| line.starts_with("ERROR: "))
                .unwrap_or_else(|| panic!("no error line: {what}"));
            assert!(error.contains(words), "{what}");
            assert!(error.contains(path), "the folder is named: {what}");
            assert!(
                error.ends_with(&format!("; {refusal}")),
                "says that nothing was done: {what}"
            );
            // It stops at the first folder that fails.
            assert_eq!(stat_calls(&run), chain[..=depth], "{what}");
        }
    }
}

#[test]
fn uninstall_and_install_use_the_same_folder_check() {
    let install = read(INSTALL);
    let uninstall = read(UNINSTALL);
    let common = read(COMMON);
    // One check, defined once, in common.sh, and in neither script.
    only_line(&common, "require_root_only_dir() {");
    for script in [&install, &uninstall] {
        assert!(lines_with(script, "require_root_only_dir() {").is_empty());
    }
    // Each script ends the refusal in its own words.
    assert_eq!(constant(&install, "REFUSAL"), "refusing to install");
    let body = function_body(&common, "require_root_only_dir");
    assert_eq!(body.matches("die \"").count(), 7, "{body}");
    assert_eq!(
        body.matches("; ${REFUSAL}\"").count(),
        7,
        "every refusal ends with it: {body}"
    );
}

/// A new, empty directory for one test, and its path without symlinks.
fn scratch_dir(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("fsw-scripts-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    let dir = dir.canonicalize().expect("canonical scratch dir");
    let text = dir.to_str().expect("utf-8 path").to_owned();
    assert!(!text.contains('\''), "the path is put in single quotes");
    text
}

/// A shell line that prints `name` if `planned` says the file is listed.
fn say_if_planned(path: &str, name: &str) -> String {
    format!("if planned '{path}'; then echo {name}; fi\n")
}

#[test]
fn uninstall_plans_only_files_that_exist_under_checked_folders() {
    let dir = scratch_dir("plan");
    let present = format!("{dir}/present");
    let dangling = format!("{dir}/dangling");
    let absent = format!("{dir}/absent");
    std::fs::write(&present, "").unwrap();
    std::os::unix::fs::symlink(format!("{dir}/nowhere"), &dangling).unwrap();

    // A file that is not there: skipped quietly, without looking at
    // any folder, and not listed.
    let tail = format!(
        "plan_removal '{absent}'\n{}echo after",
        say_if_planned(&absent, "absent")
    );
    let run = run_dir_functions(None, &tail);
    assert_eq!(
        (run.code, run.out.as_str()),
        (Some(0), "after\n"),
        "{run:?}"
    );
    assert_eq!(run.err, "", "no folder is looked at for an absent file");

    // Files that are there (a dangling symlink counts) are listed after
    // every folder above them passed; the absent one between them is not.
    let tail = format!(
        "plan_removal '{present}' '{absent}' '{dangling}'\n{}{}{}{}echo after",
        say_if_planned(&present, "present"),
        say_if_planned(&absent, "absent"),
        say_if_planned(&dangling, "dangling"),
        // Only whole paths match, never a prefix of one.
        say_if_planned(&format!("{dir}/pres"), "prefix"),
    );
    let run = run_dir_functions(None, &tail);
    assert_eq!(
        (run.code, run.out.as_str()),
        (Some(0), "present\ndangling\nafter\n"),
        "{run:?}"
    );
    let calls = stat_calls(&run);
    assert_eq!(calls.first(), Some(&"/"));
    assert_eq!(calls.last(), Some(&dir.as_str()));
    assert_eq!(calls.iter().filter(|c| **c == dir).count(), 2, "{calls:?}");

    // A folder above an existing file fails the check: the script
    // stops there. Nothing is listed, and nothing after it runs.
    for odd_path in [dir.as_str(), "/"] {
        let odd = OddDir {
            path: odd_path,
            stat: Some("501 755 Directory"),
            acl: None,
        };
        let run = run_dir_functions(Some(&odd), &tail);
        assert_eq!(run.code, Some(1), "{run:?}");
        assert_eq!(run.out, "", "{run:?}");
        assert!(
            run.err.contains(&format!(
                "ERROR: {odd_path} is not owned by root (owner uid 501); nothing was stopped or removed\n"
            )),
            "{run:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uninstall_checks_folders_before_it_stops_or_removes_anything() {
    let uninstall = read(UNINSTALL);
    let common = read(COMMON);
    let lines: Vec<&str> = uninstall.lines().collect();

    // The plan: every file the uninstaller may remove, looked at once,
    // before anything is changed.
    let plan = only_line(&uninstall, &format!("plan_removal {UNINSTALL_FILES}"));
    assert_eq!(lines[plan - 1], format!("plan_removal {UNINSTALL_FILES}"));
    let start = only_line(&uninstall, "removed=0");
    let call = only_line(&uninstall, "stop_job \"");
    assert!(plan < start && start < call);
    // Removed counts the stop only if it stopped something.
    assert_eq!(
        lines[call],
        "if [ \"${stopped}\" -eq 1 ]; then removed=1; fi"
    );
    // No root command runs before the plan, so "nothing was stopped or
    // removed" is true when a folder is refused.
    let sudo_lines = code_lines_with(&uninstall, "/usr/bin/sudo ");
    assert!(!sudo_lines.is_empty());
    for n in &sudo_lines {
        assert!(plan < *n, "line {n}: sudo before the folder check");
    }

    // In the plan, a file is listed only after its folders passed.
    let body = function_body(&common, "plan_removal");
    let body_lines: Vec<&str> = body.lines().map(str::trim).collect();
    let exists = body_lines
        .iter()
        .position(|l| *l == "if path_exists \"${path}\"; then")
        .expect("looks whether the file is there");
    assert_eq!(
        body_lines[exists + 1..exists + 4],
        [
            "require_root_only_parents \"${path}\"",
            "planned_files=\"${planned_files}${path}:\"",
            "fi"
        ]
    );
    assert_eq!(lines_with(&common, "planned_files=\"").len(), 2);

    // The removal loop goes over the same files, and removes one only
    // if the plan listed it: a file that appeared later, under folders
    // nobody checked, is left alone.
    let list = only_line(&uninstall, &format!("for path in {UNINSTALL_FILES}; do"));
    assert_eq!(lines[list], "  if planned \"${path}\"; then");
    let removal = only_line(&uninstall, "/usr/bin/sudo /bin/rm -f \"${path}\"");
    assert!(list < removal);
    let guard_end = list
        + 1
        + lines[list + 1..]
            .iter()
            .position(|l| *l == "  fi")
            .expect("end of the planned block");
    assert!(removal < guard_end, "the rm is inside the planned block");
    assert_eq!(lines[guard_end + 1], "done");
}

#[test]
fn uninstall_runs_no_root_sequence_before_the_plan() {
    // Like the installer's check after its folder checks: every call of
    // a common.sh function that runs a root command (or calls one that
    // does) comes after the plan, so "nothing was stopped or removed" is
    // true when the plan refuses a folder.
    let uninstall = read(UNINSTALL);
    let common = read(COMMON);
    let plan = only_line(&uninstall, &format!("plan_removal {UNINSTALL_FILES}"));
    let rooted = rooted_functions(&common);
    for name in &rooted {
        for line in call_lines(&uninstall, name) {
            assert!(line > plan, "`{name}` (line {line}) comes before the plan");
        }
    }
    for name in ["stop_job", "remove_old_location"] {
        assert!(!call_lines(&uninstall, name).is_empty(), "{name}");
    }
}

// ---- The old location (/usr/local/libexec) -----------------------------
//
// Versions before the move installed the program in /usr/local/libexec.
// Both routes remove a copy left there, but only through
// remove_old_location: never through plan_removal, whose refusal would
// stop the whole run (decision 13 A). An old copy that is not safe to
// remove is left, with a message, and the run goes on.

/// The functions `remove_old_location` needs, in the order they are
/// defined.
const OLD_LOCATION_FUNCTIONS: &[&str] = &[
    "path_exists",
    "require_root_only_dir",
    "require_root_only_parents",
    "remove_old_location",
];

/// A scratch folder standing in for /usr/local/libexec: the old binary
/// and the old temp name in it (neither created yet).
struct OldLocation {
    dir: String,
    dst: String,
    tmp: String,
}

fn old_location(name: &str) -> OldLocation {
    let dir = scratch_dir(name);
    OldLocation {
        dst: format!("{dir}/fseventsd-watchdog"),
        tmp: format!("{dir}/.fseventsd-watchdog.new"),
        dir,
    }
}

/// Runs `remove_old_location` (stderr merged into stdout, so the order of
/// messages and fake calls shows) with `defs`'s `die`/`step`, the old
/// paths pointing into `old`, and `extra` prelude lines. The last line
/// of the output says it returned, and `old_removed`.
fn run_remove_old_location(
    defs: &str,
    old: &OldLocation,
    as_root: &str,
    odd: Option<&OddDir<'_>>,
    extra: &str,
) -> ShellRun {
    let prelude = format!(
        "{}readonly OLD_BIN_DST='{}'\nreadonly OLD_BIN_TMP='{}'\nFSW_SCRATCH='{}'\nAS_ROOT=\"{as_root}\"\n{extra}",
        odd_dir_prelude(odd),
        old.dst,
        old.tmp,
        old.dir,
    );
    let spec = Harness {
        defs_from: defs,
        functions: OLD_LOCATION_FUNCTIONS,
        from: COMMON,
        extra: &[],
        prelude: &prelude,
    };
    run_functions(
        &spec,
        "remove_old_location 2>&1\necho \"returned old_removed=${old_removed}\"",
    )
}

/// What `remove_old_location` prints for one removed file.
fn removed_output(path: &str, as_root: &str) -> String {
    let sudo = if as_root.is_empty() {
        String::new()
    } else {
        format!("sudo fake_rm -f {path}\n")
    };
    format!("\n==> removing the old copy {path}\n{sudo}rm -f {path}\n")
}

#[test]
fn remove_old_location_removes_only_plain_files_under_root_only_folders() {
    for defs in [INSTALL, UNINSTALL] {
        for as_root in ["", "fake_sudo"] {
            // Both there, plain files, every folder above root-only: each
            // is announced, then removed.
            let old = old_location("old-plain");
            std::fs::write(&old.dst, "old").unwrap();
            std::fs::write(&old.tmp, "old").unwrap();
            let run = run_remove_old_location(defs, &old, as_root, None, "");
            assert_eq!(run.code, Some(0), "{run:?}");
            assert_eq!(
                run.out,
                format!(
                    "{}{}returned old_removed=1\n",
                    removed_output(&old.dst, as_root),
                    removed_output(&old.tmp, as_root)
                ),
                "{run:?}"
            );
            assert!(!std::path::Path::new(&old.dst).exists());
            assert!(!std::path::Path::new(&old.tmp).exists());
            // The folder itself stays.
            assert!(std::path::Path::new(&old.dir).is_dir());

            // Neither there: no calls and no output.
            let run = run_remove_old_location(defs, &old, as_root, None, "");
            assert_eq!(
                (run.code, run.out.as_str(), run.err.as_str()),
                (Some(0), "returned old_removed=0\n", ""),
                "{run:?}"
            );
            let _ = std::fs::remove_dir_all(&old.dir);
        }
    }
}

#[test]
fn remove_old_location_leaves_unsafe_old_copy() {
    let not_plain = |path: &str| {
        format!(
            "\n==> left {path} in place: it is not a plain file; it is not running, so delete it yourself if you want it gone\n"
        )
    };
    let unsafe_folder = |path: &str| {
        format!(
            "\n==> left {path} in place: a folder above it can be changed by users other than root; it is not running, so delete it yourself if you want it gone\n"
        )
    };
    for defs in [INSTALL, UNINSTALL] {
        for as_root in ["", "fake_sudo"] {
            // A folder above it that others can change: owned by a user,
            // group-writable, or with an ACL entry that allows others in.
            let acl = Some(" 0: user:someone allow add_file,delete_child");
            for (stat, acl) in [
                (Some("501 755 Directory"), None),
                (Some("0 775 Directory"), None),
                (Some("0 755 Directory"), acl),
            ] {
                let old = old_location("old-folder");
                std::fs::write(&old.dst, "old").unwrap();
                let odd = OddDir {
                    path: &old.dir,
                    stat,
                    acl,
                };
                let run = run_remove_old_location(defs, &old, as_root, Some(&odd), "");
                assert_eq!(run.code, Some(0), "{run:?}");
                assert_eq!(
                    run.out,
                    format!("{}returned old_removed=0\n", unsafe_folder(&old.dst)),
                    "{run:?}"
                );
                assert!(std::path::Path::new(&old.dst).is_file(), "kept");
                let _ = std::fs::remove_dir_all(&old.dir);
            }

            // A symlink (even one to a plain file) and a directory: left
            // without looking further.
            let old = old_location("old-odd");
            std::fs::write(format!("{}/target", old.dir), "x").unwrap();
            std::os::unix::fs::symlink(format!("{}/target", old.dir), &old.dst).unwrap();
            std::fs::create_dir(&old.tmp).unwrap();
            let run = run_remove_old_location(defs, &old, as_root, None, "");
            assert_eq!(run.code, Some(0), "{run:?}");
            assert_eq!(
                run.out,
                format!(
                    "{}{}returned old_removed=0\n",
                    not_plain(&old.dst),
                    not_plain(&old.tmp)
                ),
                "{run:?}"
            );
            assert!(std::fs::symlink_metadata(&old.dst).is_ok(), "link kept");
            assert!(std::path::Path::new(&old.tmp).is_dir(), "folder kept");
            let _ = std::fs::remove_dir_all(&old.dir);

            // A file that rm did not remove: said so, not counted.
            let old = old_location("old-stuck");
            std::fs::write(&old.dst, "old").unwrap();
            let leave = format!("RM_LEAVE='{}'\n", old.dst);
            let run = run_remove_old_location(defs, &old, as_root, None, &leave);
            assert_eq!(run.code, Some(0), "{run:?}");
            assert_eq!(
                run.out,
                format!(
                    "{}\n==> could not remove {}; it is not running, so delete it yourself if you want it gone\nreturned old_removed=0\n",
                    removed_output(&old.dst, as_root),
                    old.dst
                ),
                "{run:?}"
            );
            let _ = std::fs::remove_dir_all(&old.dir);
        }
    }
}

#[test]
fn remove_old_location_sets_old_removed() {
    // Removed: 1. Only the temp there: still 1 (something was removed).
    let old = old_location("old-flag");
    std::fs::write(&old.tmp, "old").unwrap();
    let run = run_remove_old_location(UNINSTALL, &old, "", None, "");
    assert!(run.out.ends_with("returned old_removed=1\n"), "{run:?}");
    // Absent: stays 0.
    let run = run_remove_old_location(UNINSTALL, &old, "", None, "");
    assert!(run.out.ends_with("returned old_removed=0\n"), "{run:?}");
    // Unsafe: stays 0.
    std::fs::write(&old.dst, "old").unwrap();
    let odd = OddDir {
        path: &old.dir,
        stat: Some("501 755 Directory"),
        acl: None,
    };
    let run = run_remove_old_location(UNINSTALL, &old, "", Some(&odd), "");
    assert!(run.out.ends_with("returned old_removed=0\n"), "{run:?}");
    let _ = std::fs::remove_dir_all(&old.dir);

    // Statically: set only by remove_old_location, and only right after
    // the file was seen to be gone.
    let common = read(COMMON);
    let body = function_body(&common, "remove_old_location");
    // The harness copies the top-level `old_removed=0` with the other
    // globals; there is exactly one.
    assert_eq!(common.lines().filter(|l| *l == "old_removed=0").count(), 1);
    assert_eq!(lines_with(&common, "old_removed=1").len(), 1);
    assert!(body.contains("old_removed=1"));
    assert!(body.contains("return 0"), "it always returns 0");
}

#[test]
fn stale_temps_are_cleared_in_both_locations() {
    // The old temp name goes through remove_old_location ...
    let old = old_location("old-temp");
    std::fs::write(&old.tmp, "half-copied").unwrap();
    let run = run_remove_old_location(INSTALL, &old, "fake_sudo", None, "");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(
        run.out.contains(&removed_output(&old.tmp, "fake_sudo")),
        "{run:?}"
    );
    assert!(!std::path::Path::new(&old.tmp).exists());
    let _ = std::fs::remove_dir_all(&old.dir);
    // ... and the new one is cleared by the installer before it copies.
    let install = read(INSTALL);
    let clear = only_line(
        &install,
        "/usr/bin/sudo /bin/rm -f \"${BIN_TMP}\" \"${PLIST_TMP}\"",
    );
    let copy = only_line(&install, "\"${BUILT}\" \"${BIN_TMP}\"");
    assert!(clear < copy);
}

#[test]
fn remove_old_location_checks_in_order_and_never_dies() {
    let common = read(COMMON);
    let body = function_body(&common, "remove_old_location");
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    let at = |needle: &str| {
        lines
            .iter()
            .position(|l| *l == needle)
            .unwrap_or_else(|| panic!("`{needle}` in:\n{body}"))
    };
    let each = at("for path in \"${OLD_BIN_DST}\" \"${OLD_BIN_TMP}\"; do");
    let absent = at("if ! path_exists \"${path}\"; then");
    let odd = at("if [ -L \"${path}\" ] || [ ! -f \"${path}\" ]; then");
    let parents = at("if ( require_root_only_parents \"${path}\" ) >/dev/null 2>&1; then");
    let said = at("step \"removing the old copy ${path}\"");
    let rm = at("${AS_ROOT:+\"$AS_ROOT\"} /bin/rm -f \"${path}\" || true");
    assert!(each < absent && absent < odd && odd < parents);
    assert_eq!((said, rm), (parents + 1, parents + 2));
    // The folder check runs in a subshell: its refusal ends only that.
    // No other line can stop the script.
    for line in &lines {
        let code = code_of(line);
        assert!(!code.contains("die"), "{line}");
        assert!(!code.contains("exit"), "{line}");
    }
    assert_eq!(code_lines_with(&body, "/bin/rm").len(), 1);
    // The comment above it says why the subshell is safe in an if.
    let lines: Vec<&str> = common.lines().collect();
    let opening = only_line(&common, "remove_old_location() {");
    let comment = lines[..opening - 1]
        .iter()
        .rev()
        .take_while(|l| l.starts_with('#'))
        .copied()
        .collect::<Vec<_>>();
    assert!(
        comment.iter().any(|l| l.contains("every failure in")),
        "{comment:?}"
    );
    assert!(
        comment.iter().any(|l| l.contains("explicit die or exit")),
        "{comment:?}"
    );
}

#[test]
fn install_removes_old_location_after_start() {
    let install = read(INSTALL);
    let lines: Vec<&str> = install.lines().collect();
    let calls = call_lines(&install, "remove_old_location");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(lines[calls[0] - 1], "remove_old_location", "unconditional");
    let start = only_line(&install, "start_job_and_wait_for_start_line");
    let check = only_line(&install, "if /usr/bin/sudo \"${BIN_DST}\" --check; then");
    assert!(start < calls[0] && calls[0] < check);
}

#[test]
fn uninstall_never_plans_the_old_location() {
    // (That the source uninstaller's plan and loop name exactly the six
    // new-location files is `uninstall_plans_only_new_location_files`.)
    for file in [UNINSTALL, "pkg/uninstall-helper.sh"] {
        let text = read(file);
        for line in text.lines() {
            if line.contains("plan_removal") || line.contains("for path in") {
                for old in ["OLD_BIN_DST", "OLD_BIN_TMP"] {
                    assert!(!line.contains(old), "{file}: {line}");
                }
            }
        }
    }
}

#[test]
fn uninstall_plans_only_new_location_files() {
    // Review Focus 5: the plan and the removal loop name exactly the six
    // new-location files, the helper last, and nothing of the old
    // location (that goes through remove_old_location; DC11).
    let uninstall = read(UNINSTALL);
    let lines: Vec<&str> = uninstall.lines().collect();
    let plan = only_line(&uninstall, "plan_removal ");
    assert_eq!(
        lines[plan - 1],
        "plan_removal \"${BIN_DST}\" \"${PLIST_DST}\" \"${BIN_TMP}\" \"${PLIST_TMP}\" \"${HELPER_TMP}\" \"${HELPER_DST}\""
    );
    let list = only_line(&uninstall, "for path in ");
    assert_eq!(
        lines[list - 1],
        "for path in \"${BIN_DST}\" \"${PLIST_DST}\" \"${BIN_TMP}\" \"${PLIST_TMP}\" \"${HELPER_TMP}\" \"${HELPER_DST}\"; do"
    );
    for line in [lines[plan - 1], lines[list - 1]] {
        assert!(!line.contains("OLD_BIN"), "{line}");
        assert!(
            line.trim_end_matches("; do").ends_with("\"${HELPER_DST}\""),
            "{line}"
        );
    }
}

#[test]
fn uninstall_forgets_the_receipt_after_removing() {
    // Like the helper, the source uninstaller forgets the package
    // receipt, so a package install removed from source leaves none
    // (spec §1). It comes after the old location is dealt with.
    let uninstall = read(UNINSTALL);
    let lines: Vec<&str> = uninstall.lines().collect();
    let calls = call_lines(&uninstall, "forget_receipt");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(lines[calls[0] - 1], "forget_receipt", "unconditional");
    let list = only_line(&uninstall, &format!("for path in {UNINSTALL_FILES}; do"));
    let done = list
        + lines[list..]
            .iter()
            .position(|l| *l == "done")
            .expect("end of the removal loop")
        + 1;
    let old = call_lines(&uninstall, "remove_old_location");
    assert_eq!(old.len(), 1);
    assert!(
        done < old[0] && old[0] < calls[0],
        "{done} {old:?} {calls:?}"
    );
    // Before the summary.
    assert!(calls[0] < only_line(&uninstall, "step \"Summary\""));
    // forget_receipt runs a root command, so it is one of the functions
    // uninstall_runs_no_root_sequence_before_the_plan keeps after the plan.
    assert!(rooted_functions(&read(COMMON)).contains(&"forget_receipt".to_owned()));
}

#[test]
fn uninstall_sh_calls_remove_old_location_after_stop_job() {
    let uninstall = read(UNINSTALL);
    let lines: Vec<&str> = uninstall.lines().collect();
    let calls = call_lines(&uninstall, "remove_old_location");
    assert_eq!(calls.len(), 1, "{calls:?}");
    let call = calls[0];
    assert_eq!(lines[call - 1], "remove_old_location", "unconditional");
    let stop = only_line(&uninstall, "stop_job \"");
    let list = only_line(&uninstall, &format!("for path in {UNINSTALL_FILES}; do"));
    let done = list
        + lines[list..]
            .iter()
            .position(|l| *l == "done")
            .expect("end of the removal loop");
    assert!(stop < call && done < call);
    assert_eq!(
        lines[call],
        "if [ \"${old_removed}\" -eq 1 ]; then removed=1; fi"
    );
    // Before the summary that reads removed.
    assert!(call < only_line(&uninstall, "if [ \"${removed}\" -eq 1 ]; then"));
}

/// Runs the source uninstaller's `print_summary` with `removed` and
/// `receipt_forgotten` set, against scratch stand-ins for the log, the
/// lock folder and the old location.
fn run_uninstall_summary(dir: &str, removed: u8, forgotten: u8) -> ShellRun {
    let prelude = format!(
        "readonly LOG_FILE='{dir}/log'\nreadonly LOCK_DIR='{dir}/lock'\n\
         readonly OLD_BIN_DST='{dir}/old'\nreadonly OLD_BIN_TMP='{dir}/old.new'\n\
         removed={removed}\n"
    );
    let spec = Harness {
        defs_from: UNINSTALL,
        functions: &["path_exists"],
        from: COMMON,
        extra: &["print_summary"],
        prelude: &prelude,
    };
    run_functions(
        &spec,
        &format!("receipt_forgotten={forgotten}\nprint_summary\necho finished"),
    )
}

#[test]
fn uninstall_summary_says_what_was_done() {
    let dir = scratch_dir("summary");
    let head = "\n==> Summary\n";
    let no_log = format!("There is no log file at {dir}/log.\nfinished\n");
    let run = |removed, forgotten| {
        let run = run_uninstall_summary(&dir, removed, forgotten);
        assert_eq!((run.code, run.err.as_str()), (Some(0), ""), "{run:?}");
        run.out
    };
    // Something removed: uninstalled, whatever else happened.
    for forgotten in [0, 1] {
        assert_eq!(
            run(1, forgotten),
            format!("{head}fseventsd-watchdog is uninstalled.\n{no_log}")
        );
    }
    // Nothing removed and nothing there.
    assert_eq!(
        run(0, 0),
        format!("{head}Nothing to remove: fseventsd-watchdog is not installed.\n{no_log}")
    );
    // Only the receipt was forgotten.
    assert_eq!(
        run(0, 1),
        format!("{head}Forgot the installer receipt.\n{no_log}")
    );
    // An old copy (or its temporary name) was left in place: never
    // "not installed".
    for old in ["old", "old.new"] {
        let path = format!("{dir}/{old}");
        std::fs::create_dir(&path).unwrap();
        assert_eq!(run(0, 0), format!("{head}Nothing removed.\n{no_log}"));
        assert_eq!(
            run(0, 1),
            format!("{head}Forgot the installer receipt.\n{no_log}")
        );
        std::fs::remove_dir(&path).unwrap();
    }
    // The kept log and lock folder.
    std::fs::write(format!("{dir}/log"), "x").unwrap();
    std::fs::create_dir(format!("{dir}/lock")).unwrap();
    assert_eq!(
        run(1, 0),
        format!(
            "{head}fseventsd-watchdog is uninstalled.\n\
             Kept the log: {dir}/log\n\
             Delete it yourself if you no longer want it.\n\
             Kept the lock folder: {dir}/lock\n\
             It holds one empty file. macOS clears it the next time the Mac starts,\n\
             and it does not get in the way of installing again.\n\
             finished\n"
        )
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scripts_mention_no_old_install_path() {
    for file in [INSTALL, UNINSTALL] {
        for (i, line) in read(file).lines().enumerate() {
            assert!(
                !line.contains("/usr/local/libexec"),
                "{file}:{}: {line}",
                i + 1
            );
        }
    }
    let common = read(COMMON);
    let mentions: Vec<&str> = common
        .lines()
        .filter(|l| l.contains("/usr/local/libexec"))
        .collect();
    assert_eq!(
        mentions,
        [
            format!("readonly OLD_BIN_DST=\"{OLD_BINARY_PATH}\""),
            format!("readonly OLD_BIN_TMP=\"{OLD_BINARY_TMP}\""),
        ]
    );
}

#[test]
fn start_job_starts_and_waits_for_the_start_line() {
    let run = |defs: &str, as_root: &str, bootstrap: u8, start: u8, found_at: u8| {
        let prelude = format!(
            "readonly PLIST_DST=\"/nonexistent/test.plist\"\n\
             readonly LOG_FILE=\"/nonexistent/test.log\"\n\
             readonly START_WAIT_SECONDS=3\n\
             AS_ROOT=\"{as_root}\"\n\
             BOOTSTRAP_STATUS={bootstrap}\n\
             START_STATUS={start}\n\
             START_FOUND_AT={found_at}\n\
             LOG_LINES=7\n"
        );
        let spec = Harness {
            defs_from: defs,
            functions: &["start_job_and_wait_for_start_line"],
            from: COMMON,
            extra: &[],
            prelude: &prelude,
        };
        run_functions(
            &spec,
            "saw_start=9\n\
             if start_job_and_wait_for_start_line >/dev/null; then r=0; else r=\"$?\"; fi\n\
             printf '%s' \"${launchctl_log}\"\n\
             echo \"returned ${r} saw_start=${saw_start} sleeps=${sleeps}\"",
        )
    };
    let bootstrap = "launchctl bootstrap system /nonexistent/test.plist\n";
    for defs in [INSTALL, UNINSTALL] {
        for as_root in ["", "fake_sudo"] {
            // bootstrap fails: returns 1, before any waiting.
            let r = run(defs, as_root, 5, 0, 0);
            assert_eq!(r.code, Some(0), "{r:?}");
            assert_eq!(
                r.out,
                format!("{bootstrap}returned 1 saw_start=9 sleeps=0\n"),
                "{r:?}"
            );
            // The start line is there: found at once.
            let r = run(defs, as_root, 0, 0, 0);
            assert_eq!(
                r.out,
                format!("{bootstrap}returned 0 saw_start=1 sleeps=0\n"),
                "{r:?}"
            );
            // It never appears: 0 after START_WAIT_SECONDS one-second tries.
            let r = run(defs, as_root, 0, 1, 0);
            assert_eq!(
                r.out,
                format!("{bootstrap}returned 0 saw_start=0 sleeps=3\n"),
                "{r:?}"
            );
            // It appears only during the last sleep: the probe after
            // that sleep finds it (the 4th probe, after 3 sleeps).
            let r = run(defs, as_root, 0, 1, 4);
            assert_eq!(
                r.out,
                format!("{bootstrap}returned 0 saw_start=1 sleeps=3\n"),
                "{r:?}"
            );
            // Found on the 2nd probe: stops after 1 sleep.
            let r = run(defs, as_root, 0, 1, 2);
            assert_eq!(
                r.out,
                format!("{bootstrap}returned 0 saw_start=1 sleeps=1\n"),
                "{r:?}"
            );
            if as_root == "fake_sudo" {
                assert!(
                    r.err
                        .contains("sudo fake_launchctl bootstrap system /nonexistent/test.plist\n"),
                    "{r:?}"
                );
            }
        }
    }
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
        // Uninstall: the installed helper, and the script for older
        // source installs that do not have it.
        "./scripts/uninstall.sh",
        "sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall",
        // The files it installs.
        BINARY_PATH,
        PRODUCTION.log_file,
        PRODUCTION.lock_dir,
        // The lock folder is new at every boot.
        "recreates it at every boot",
        // The binary's folder, created if missing.
        "/Library/PrivilegedHelperTools",
        "mode 1755",
        // Install and trust: the package route first, then the source
        // route, each with its own trust note.
        "## Install",
        "releases/latest/download/fseventsd-watchdog.pkg",
        "Download the installer",
        "Background Items Added",
        "David Sifry",
        "## Build from source",
        "## Signed and notarized releases",
        "pkgutil --check-signature",
        // A failed install, for the package and for the script.
        "## If the install fails",
        "Show All Logs",
        "fseventsd-watchdog:",
        "ERROR:",
        // A folder that is not safe: the three refusals and their fixes,
        // removing only the access-control entry that allows.
        "is not owned by root",
        "sudo chown root:wheel FOLDER",
        "is writable by its group or by everyone",
        "sudo chmod go-w FOLDER",
        "has an access-control entry that allows other users in",
        "ls -led FOLDER",
        "sudo chmod -a# N FOLDER",
        "normally have no extra rules",
        "Do not remove rules that say `deny`",
        "open an issue",
        // The cues for a folder refusal quote how the refusals end.
        "it is not safe to install there",
        "refusing to install",
        "nothing was stopped or removed",
        // An old copy left in place after a successful install.
        "it is not running, so delete it yourself if you want it gone",
        "The install itself worked",
        // shasum: only the exact OK line means the file was checked.
        "anything else means your file was not checked",
        // A rustup build first downloads the pinned toolchain.
        "rust-toolchain.toml",
        "1.100.1",
        // Updating and uninstall.
        "## Updating",
        "--version",
        "releases.atom",
        "## Uninstall",
        "Uninstall-fseventsd-watchdog.pkg",
        // Licence.
        "GPL-3.0-or-later",
    ] {
        assert!(readme.contains(needle), "README must mention `{needle}`");
    }
    assert!(readme.contains(&plist_path()));
    assert!(readme.contains(&format!("sudo {BINARY_PATH} --check")));
    // Install and uninstall remove an old copy only if that is safe,
    // and the README does not promise more.
    for needle in [
        "otherwise it leaves it there, with a message",
        "Removes an old copy",
        "assembles the uninstaller",
        "Copies three files into place",
        "launchd job file and the uninstaller",
    ] {
        assert!(readme.contains(needle), "README must mention `{needle}`");
    }
    // The old location is gone from the instructions; only the lines
    // saying that an upgrade and the uninstaller remove the old copy
    // name it.
    for gone in [
        "/usr/local/libexec/fseventsd-watchdog --check",
        "If `/usr/local`",
        // Removes every access-control entry, also any `deny` entry.
        "chmod -N",
        // An unverified claim about stock entries on these folders.
        "deny delete",
        // Cues that uninstall refusals never match, and claims that
        // are no longer true.
        "says a folder is not safe",
        "without saying so",
        "other than what `cargo` needs",
        "coming soon",
        "PLACEHOLDER",
    ] {
        assert!(!readme.contains(gone), "README still has `{gone}`");
    }
    // Checked per paragraph, so rewrapping cannot break it.
    let old_mentions: Vec<&str> = readme
        .split("\n\n")
        .filter(|para| para.contains("/usr/local"))
        .collect();
    assert!(!old_mentions.is_empty());
    for para in old_mentions {
        assert!(para.contains("removes"), "{para}");
    }

    // The Team ID: the placeholder until C7 fills it, then a real one,
    // the same in every slot.
    let mut ids = Vec::new();
    for (before, after) in [
        ("Team ID `", "`"),
        ("Developer ID Installer: ", ")"),
        ("If the Team ID in brackets is not `", "`"),
    ] {
        let mut rest = readme.as_str();
        while let Some(at) = rest.find(before) {
            rest = &rest[at + before.len()..];
            let slot = &rest[..rest.find(after).expect("slot end")];
            // The signer line holds "NAME (TEAM ID": keep the bracket part.
            let slot = slot.rsplit('(').next().expect("slot");
            ids.push(slot.to_string());
        }
    }
    assert_eq!(ids.len(), 3, "{ids:?}");
    for id in &ids {
        assert!(
            id == "TEAM-ID-PLACEHOLDER" || is_team_id(id),
            "README Team ID slot: {id}"
        );
    }
    assert!(ids.iter().all(|id| id == &ids[0]), "{ids:?}");

    // The old-copy guidance: each reason quoted from common.sh, and
    // `sudo rm` only with "could not remove" (the one reason printed
    // after the folders above passed the check), never with the others.
    let common = read("pkg/lib/common.sh");
    let unsafe_reasons = [
        "a folder above it can be changed by users other than root",
        "it is not a plain file",
    ];
    let safe_reason = "could not remove";
    for reason in unsafe_reasons.iter().chain([&safe_reason]) {
        assert!(common.contains(reason), "the scripts say: {reason}");
        assert!(readme.contains(reason), "README quotes: {reason}");
    }
    let at = readme
        .find("### If it says an old copy was left in place")
        .expect("an old-copy part");
    let end = readme[at..]
        .find("### If a folder is not safe")
        .expect("then the unsafe-folder part");
    let part = &readme[at..at + end];
    let mut bullets = part.split("\n- ");
    assert!(!bullets.next().expect("intro").contains("sudo rm"));
    let bullets: Vec<&str> = bullets.collect();
    for bullet in &bullets {
        if unsafe_reasons.iter().any(|r| bullet.contains(r)) {
            assert!(!bullet.contains("sudo rm"), "{bullet}");
            assert!(bullet.contains("leave it in place"), "{bullet}");
            assert!(bullet.contains("open an issue"), "{bullet}");
        }
        if bullet.contains("sudo rm") {
            assert!(bullet.contains(safe_reason), "{bullet}");
            assert!(bullet.contains("If you recognise the path"), "{bullet}");
        }
    }
    assert!(
        bullets
            .iter()
            .any(|b| b.contains(safe_reason) && b.contains("sudo rm"))
    );
}

/// A real Team ID: ten capital letters and digits.
fn is_team_id(s: &str) -> bool {
    s.len() == 10
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

// ---- Is the job loaded? Three answers, not two ------------------------
//
// `launchctl print system/<label>` exits 0 for a loaded job and 113 for
// a label launchd does not know. Any other status is a failure of the
// question itself, and must never be read as "not loaded": the scripts
// would then replace or remove the files of a job that is still loaded.

/// The common.sh functions that ask launchd about the job, in the order
/// they are defined. Only these (plus the installer's `on_exit`) are
/// ever run by these tests.
const JOB_FUNCTIONS: &[&str] = &[
    "query_job",
    "job_loaded_or_die",
    "wait_until_unloaded",
    "die_not_unloaded",
];

/// Statuses `launchctl print` could give other than 0 (loaded) and 113
/// (no such job): ordinary failures, the neighbours of 113, "cannot
/// run", and "killed by a signal".
const UNCLEAR_STATUSES: &[u8] = &[1, 2, 3, 5, 37, 64, 112, 114, 125, 126, 127, 137, 143, 255];

/// Runs `tail` in a fresh bash that has `script`'s `die` and
/// `fail_closed`, common.sh's job functions and `path_exists`, and
/// `script`'s `extra` functions defined, with `/bin/launchctl` replaced by a fake that
/// exits with `statuses` in turn (the last repeating) and `/bin/sleep`
/// by a counter. The fake counts its calls in `calls`, the sleeps are
/// counted in `sleeps`.
fn run_job_functions(script: &str, extra: &[&str], statuses: &[u8], tail: &str) -> ShellRun {
    run_job_functions_with_bin(
        script,
        extra,
        statuses,
        "/nonexistent/fseventsd-watchdog",
        tail,
    )
}

/// `run_job_functions` with `BIN_DST` set to `bin`.
fn run_job_functions_with_bin(
    script: &str,
    extra: &[&str],
    statuses: &[u8],
    bin: &str,
    tail: &str,
) -> ShellRun {
    let statuses: Vec<String> = statuses.iter().map(u8::to_string).collect();
    let prelude = format!(
        "readonly LABEL=\"test.label\"\n\
         readonly UNLOAD_WAIT_SECONDS=3\n\
         readonly BIN_DST=\"${{FSW_BIN}}\"\n\
         statuses=({})\n",
        statuses.join(" ")
    );
    let mut functions = JOB_FUNCTIONS.to_vec();
    functions.push("path_exists");
    let spec = Harness {
        defs_from: script,
        functions: &functions,
        from: COMMON,
        extra,
        prelude: &prelude,
    };
    run_functions_env(&spec, tail, &[("FSW_BIN", bin)])
}

#[test]
fn job_query_has_three_answers() {
    for script in [INSTALL, UNINSTALL] {
        let show = "query_job\nprintf '%s %s\\n' \"${job_state}\" \"${launchctl_status}\"";
        let run = run_job_functions(script, &[], &[0], show);
        assert_eq!(run.out, "loaded 0\n", "{script}: {run:?}");
        let run = run_job_functions(script, &[], &[113], show);
        assert_eq!(run.out, "absent 113\n", "{script}: {run:?}");
        for &status in UNCLEAR_STATUSES {
            let run = run_job_functions(script, &[], &[status], show);
            assert_eq!(run.out, format!("unknown {status}\n"), "{script}: {run:?}");
            assert_eq!(run.code, Some(0), "{script}: asking never ends the script");
        }
        // An earlier answer never stands in for a failed question.
        let twice = format!("query_job\n{show}");
        for first in [0, 113] {
            let run = run_job_functions(script, &[], &[first, 5], &twice);
            assert_eq!(run.out, "unknown 5\n", "{script}: {run:?}");
        }
    }
}

#[test]
fn only_one_place_asks_launchd_and_only_one_decides() {
    let common = read(COMMON);
    // The one `launchctl print`, inside `query_job`, keeping its exit
    // status.
    let asks = code_lines_with(&common, "launchctl print");
    assert_eq!(asks.len(), 1, "{COMMON}");
    let ask =
        "  /bin/launchctl print \"system/${LABEL}\" >/dev/null 2>&1 || launchctl_status=\"$?\"";
    assert_eq!(common.lines().nth(asks[0] - 1), Some(ask));
    let body = function_body(&common, "query_job");
    assert!(body.contains(ask));
    // Exactly one line can say "loaded" and one "absent", each for one
    // exact status; everything else is "unknown".
    only_line(&common, "readonly LAUNCHCTL_NO_SUCH_JOB=113");
    let loaded = only_line(&common, "job_state=\"loaded\"");
    let absent = only_line(&common, "job_state=\"absent\"");
    let lines: Vec<&str> = common.lines().collect();
    assert_eq!(lines[loaded - 1], "    0) job_state=\"loaded\" ;;");
    assert_eq!(
        lines[absent - 1],
        "    \"${LAUNCHCTL_NO_SUCH_JOB}\") job_state=\"absent\" ;;"
    );
    assert_eq!(lines[absent], "    *) job_state=\"unknown\" ;;");
    assert!(body.contains(lines[loaded - 1]) && body.contains(lines[absent - 1]));

    for name in [INSTALL, UNINSTALL] {
        let script = read(name);
        // Neither script asks launchd itself.
        assert!(code_lines_with(&script, "launchctl").is_empty(), "{name}");
        // The old yes/no question is gone.
        assert!(!script.contains("job_loaded;"), "{name}");
        assert!(!script.contains("job_loaded()"), "{name}");
    }
    assert!(!common.contains("job_loaded;"));
    assert!(!common.contains("job_loaded()"));

    // Nothing uses the exit status of `query_job` as an answer: every
    // call is a plain statement, followed by a look at `job_state`.
    let install = read(INSTALL);
    for (name, script, callers) in [
        (
            COMMON,
            &common,
            &["job_loaded_or_die", "wait_until_unloaded"][..],
        ),
        (INSTALL, &install, &["on_exit"][..]),
        (UNINSTALL, &read(UNINSTALL), &[][..]),
    ] {
        let lines: Vec<&str> = script.lines().collect();
        let calls: Vec<usize> = lines_with(script, "query_job")
            .into_iter()
            .filter(|&n| lines[n - 1] != "query_job() {")
            .collect();
        assert_eq!(calls.len(), callers.len(), "{name}: {calls:?}");
        for (call, caller) in calls.iter().zip(callers) {
            assert_eq!(lines[call - 1].trim(), "query_job", "{name}:{call}");
            let body = function_body(script, caller);
            assert!(body.contains("query_job\n"), "{name}: {caller}");
        }
        // `job_state` is read only by those callers and by the message
        // for a wait that gave up; the main flow never reads it.
        let readers: Vec<&str> = if name == COMMON {
            vec![
                "job_loaded_or_die",
                "wait_until_unloaded",
                "die_not_unloaded",
            ]
        } else {
            callers.to_vec()
        };
        for n in lines_with(script, "${job_state}") {
            let inside = readers
                .iter()
                .any(|f| function_body(script, f).contains(lines[n - 1]));
            assert!(inside, "{name}:{n} reads job_state outside the helpers");
        }
    }
}

#[test]
fn main_flow_stops_when_launchd_gives_no_clear_answer() {
    let branch = "if job_loaded_or_die \"x\"; then echo yes; else echo no; fi\necho after";
    for script in [INSTALL, UNINSTALL] {
        let run = run_job_functions(script, &[], &[0], branch);
        assert_eq!((run.code, run.out.as_str()), (Some(0), "yes\nafter\n"));
        let run = run_job_functions(script, &[], &[113], branch);
        assert_eq!((run.code, run.out.as_str()), (Some(0), "no\nafter\n"));
        for &status in UNCLEAR_STATUSES {
            let tail = branch.replace("\"x\"", "\"Nothing was changed.\"");
            let run = run_job_functions(script, &[], &[status], &tail);
            assert_eq!(run.code, Some(1), "{script}: {run:?}");
            assert_eq!(run.out, "", "{script}: neither branch may run: {run:?}");
            assert_eq!(
                run.err,
                format!(
                    "ERROR: cannot tell whether the watchdog is loaded: \
                     /bin/launchctl print system/test.label failed with status {status} \
                     (0 means loaded, 113 means not loaded). Nothing was changed. \
                     Run this again.\n"
                )
                .replace("/bin/launchctl", "fake_launchctl"),
                "{script}"
            );
        }
    }
}

/// The lines of `stop_job` that ask whether the job is loaded, and the
/// bootouts and wait around them, as 0-based body lines.
fn stop_job_order() -> (usize, usize, usize, usize, usize) {
    let stop = function_body(&read(COMMON), "stop_job");
    let ask1 = body_line(&stop, "if job_loaded_or_die \"${1}\"; then");
    let ask2 = body_line(&stop, "  if job_loaded_or_die \"${2}\"; then");
    let by_path = body_line(&stop, BOOTOUT_BY_PATH);
    let by_label = body_line(&stop, BOOTOUT_BY_LABEL);
    let wait = body_line(&stop, "wait_until_unloaded || die_not_unloaded \"${3}\"");
    (ask1, by_path, ask2, by_label, wait)
}

#[test]
fn install_main_flow_asks_through_the_fail_closed_helper() {
    // Both questions come before anything is replaced; the first before
    // any bootout, the second between the two bootouts.
    let (ask1, by_path, ask2, by_label, wait) = stop_job_order();
    assert!(ask1 < by_path && by_path < ask2 && ask2 < by_label);
    assert!(by_label < wait);

    let install = read(INSTALL);
    let lines: Vec<&str> = install.lines().collect();
    // The installer asks only through the shared sequence.
    assert!(lines_with(&install, "job_loaded_or_die").is_empty());
    let call = only_line(&install, "stop_job \"");
    assert_eq!(lines[call - 1], INSTALL_STOP);
    let first_copy = only_line(
        &install,
        "/usr/bin/sudo /bin/rm -f \"${BIN_TMP}\" \"${PLIST_TMP}\"",
    );
    assert!(call < first_copy);
    // What the first message says is true: no root command between
    // `changing=1` and the question.
    let changing = only_line(&install, "changing=1");
    assert_eq!(call, changing + 1);
}

#[test]
fn uninstall_main_flow_asks_through_the_fail_closed_helper() {
    let (ask1, by_path, ask2, by_label, wait) = stop_job_order();
    assert!(ask1 < by_path && by_path < ask2 && ask2 < by_label);
    assert!(by_label < wait);

    let uninstall = read(UNINSTALL);
    let lines: Vec<&str> = uninstall.lines().collect();
    assert!(lines_with(&uninstall, "job_loaded_or_die").is_empty());
    let call = only_line(&uninstall, "stop_job \"");
    assert_eq!(lines[call - 1], UNINSTALL_STOP);
    let removal = only_line(&uninstall, "/usr/bin/sudo /bin/rm -f \"${path}\"");
    assert!(call < removal);
    // "Nothing was changed" is true: the stop sequence is the first
    // thing the main flow does after `removed=0`, before any root
    // command runs.
    let start = only_line(&uninstall, "removed=0");
    let between: Vec<&str> = lines[start..call - 1]
        .iter()
        .copied()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(between, Vec::<&str>::new());
    let first_sudo_run = code_lines_with(&uninstall, "/usr/bin/sudo ")
        .into_iter()
        .find(|&n| n > start)
        .expect("a sudo line in the main flow");
    assert!(call < first_sudo_run);
}

#[test]
fn waiting_for_the_job_to_go_never_takes_a_failure_for_gone() {
    let wait = "if wait_until_unloaded; then echo gone; else echo \"gave up ${job_state}\"; fi\n\
                echo \"calls=${calls} sleeps=${sleeps}\"";
    for script in [INSTALL, UNINSTALL] {
        // Loaded, loaded, then launchd no longer knows it.
        let run = run_job_functions(script, &[], &[0, 0, 113], wait);
        assert_eq!(run.out, "gone\ncalls=3 sleeps=2\n", "{script}: {run:?}");
        // Already gone: no waiting.
        let run = run_job_functions(script, &[], &[113], wait);
        assert_eq!(run.out, "gone\ncalls=1 sleeps=0\n", "{script}: {run:?}");
        for &status in UNCLEAR_STATUSES {
            // A failed question is asked again, not taken for "gone".
            let run = run_job_functions(script, &[], &[status, 0, status, 113], wait);
            assert_eq!(run.out, "gone\ncalls=4 sleeps=3\n", "{script}: {run:?}");
            // And if it keeps failing, the wait gives up within its
            // bound (UNLOAD_WAIT_SECONDS is 3 here).
            let run = run_job_functions(script, &[], &[status], wait);
            assert_eq!(
                run.out, "gave up unknown\ncalls=4 sleeps=3\n",
                "{script}: {run:?}"
            );
        }
        let run = run_job_functions(script, &[], &[0], wait);
        assert_eq!(run.out, "gave up loaded\ncalls=4 sleeps=3\n", "{script}");
    }
}

#[test]
fn a_wait_that_gave_up_says_which_way_and_stops() {
    for (script, unchanged) in [
        (INSTALL, "no files were replaced"),
        (UNINSTALL, "no files were removed"),
    ] {
        let tail = format!("wait_until_unloaded || die_not_unloaded \"{unchanged}\"\necho after");
        let run = run_job_functions(script, &[], &[0], &tail);
        assert_eq!((run.code, run.out.as_str()), (Some(1), ""), "{script}");
        assert_eq!(
            run.err,
            format!("ERROR: the watchdog is still loaded after 3 s; {unchanged}\n"),
            "{script}"
        );
        let run = run_job_functions(script, &[], &[0, 71], &tail);
        assert_eq!((run.code, run.out.as_str()), (Some(1), ""), "{script}");
        assert_eq!(
            run.err,
            format!(
                "ERROR: cannot tell whether the watchdog has stopped: after 3 s \
                 fake_launchctl print system/test.label still fails with status 71 \
                 (0 means loaded, 113 means not loaded); {unchanged}. Run this again.\n"
            ),
            "{script}"
        );
        let run = run_job_functions(script, &[], &[5, 113], &tail);
        assert_eq!(
            (run.code, run.out.as_str()),
            (Some(0), "after\n"),
            "{script}"
        );
    }
}

#[test]
fn install_exit_handler_never_guesses_and_never_dies() {
    let install = read(INSTALL);
    // Static: inside the handler there is no second `die` or `exit`,
    // and it does not use the helper that can die.
    let body = function_body(&install, "on_exit");
    for line in body.lines() {
        let code = code_of(line);
        assert!(!code.contains("die"), "{line}");
        assert!(!code.contains("exit"), "{line}");
        assert!(!code.contains("job_loaded_or_die"), "{line}");
    }

    // Run it as the trap would: the script is ending with status 3,
    // part-way through the change.
    let tail = "changing=1\nfail() { return 3; }\nfail || on_exit\necho \"after $?\"";
    let run = run_job_functions(INSTALL, &["on_exit"], &[0], tail);
    assert_eq!((run.code, run.out.as_str()), (Some(0), "after 0\n"));
    assert!(run.err.contains("launchd still has a watchdog job loaded"));
    assert!(!run.err.contains("NOT running"), "{}", run.err);

    let run = run_job_functions(INSTALL, &["on_exit"], &[113], tail);
    assert_eq!((run.code, run.out.as_str()), (Some(0), "after 0\n"));
    assert_eq!(
        run.err,
        "\nThe watchdog is NOT running.\nFix the problem above and run ./scripts/install.sh again.\n"
    );

    for &status in UNCLEAR_STATUSES {
        let run = run_job_functions(INSTALL, &["on_exit"], &[status], tail);
        assert_eq!(
            (run.code, run.out.as_str()),
            (Some(0), "after 0\n"),
            "the handler must return, not die: {run:?}"
        );
        assert_eq!(
            run.err,
            format!(
                "\nThe install did not finish, and it could not tell whether a watchdog is running\n\
                 (fake_launchctl print system/test.label failed with status {status}).\n\
                 To find out, run: fake_launchctl print system/test.label\n\
                 To finish the install, run ./scripts/install.sh again.\n"
            )
        );
    }

    // Outside the change, or on success, it says nothing and asks nothing.
    for quiet in [
        "changing=0\nfail() { return 3; }\nfail || on_exit\necho \"calls=${calls}\"",
        "changing=1\ntrue\non_exit\necho \"calls=${calls}\"",
    ] {
        let run = run_job_functions(INSTALL, &["on_exit"], &[5], quiet);
        assert_eq!((run.out.as_str(), run.err.as_str()), ("calls=0\n", ""));
    }
}

#[test]
fn install_exit_handler_suggests_a_check_that_is_there() {
    // The handler suggests `sudo <program> --check` only when the
    // program is installed; otherwise it suggests asking launchd, which
    // needs no sudo. (In the harness /bin/launchctl reads as
    // fake_launchctl.)
    let dir = scratch_dir("exit-hint");
    let bin = format!("{dir}/fseventsd-watchdog");
    let missing = format!("{dir}/missing");
    std::fs::write(&bin, "x").unwrap();
    let tail = "changing=1\nfail() { return 3; }\nfail || on_exit";
    let launchd = "fake_launchctl print system/test.label";
    let check = format!("sudo {bin} --check");
    for (path, hint) in [(&bin, check.as_str()), (&missing, launchd)] {
        // Loaded: the job may still be going away.
        let run = run_job_functions_with_bin(INSTALL, &["on_exit"], &[0], path, tail);
        assert_eq!(run.code, Some(0), "{run:?}");
        assert_eq!(
            run.err,
            format!(
                "\nThe install did not finish. launchd still has a watchdog job loaded.\n\
                 If it was being stopped, it can be gone within a minute, so check: {hint}\n\
                 To finish the install, run ./scripts/install.sh again.\n"
            )
        );
        // No clear answer from launchd.
        let run = run_job_functions_with_bin(INSTALL, &["on_exit"], &[5], path, tail);
        assert_eq!(run.code, Some(0), "{run:?}");
        assert_eq!(
            run.err,
            format!(
                "\nThe install did not finish, and it could not tell whether a watchdog is running\n\
                 (fake_launchctl print system/test.label failed with status 5).\n\
                 To find out, run: {hint}\n\
                 To finish the install, run ./scripts/install.sh again.\n"
            )
        );
    }
    // Without the program, no suggestion needs sudo.
    let run = run_job_functions_with_bin(INSTALL, &["on_exit"], &[0], &missing, tail);
    assert!(!run.err.contains("sudo"), "{run:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_job_function_harness_refuses_real_commands() {
    // The guard in `run_functions`: a copied line that would run a real
    // program is refused. (`code_of` is what it relies on.)
    for line in [
        "  /usr/bin/sudo /bin/rm -f x",
        "  x=\"$(/bin/ls)\"",
        "  sudo true",
        "  ${AS_ROOT:+\"$AS_ROOT\"} /bin/rm -f x",
        "/usr/bin/env PATH=/x y",
    ] {
        assert!(guard_refuses(line), "{line}");
    }
    assert!(!guard_refuses(
        "  fake_launchctl print \"system/${LABEL}\" >/dev/null 2>&1 || s=\"$?\""
    ));
    // A root command whose tool has a fake runs the fake ...
    assert_eq!(
        harness_code("  ${AS_ROOT:+\"$AS_ROOT\"} /bin/rm -f x"),
        Ok("  ${AS_ROOT:+\"$AS_ROOT\"} fake_rm -f x".to_owned())
    );
    assert_eq!(
        harness_code("/usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin \"${BIN_DST}\" --check"),
        Ok("fake_env \"${BIN_DST}\" --check".to_owned())
    );
    // ... but only the exact `env -i` literal is replaced, and anything
    // else with a path is still refused.
    for line in [
        "/usr/bin/env PATH=/x y",
        "/usr/bin/env -i PATH=/usr/bin:/bin y /x",
        "  /usr/bin/sudo /bin/rm -f x",
        "  /bin/cp a b",
    ] {
        assert!(harness_code(line).is_err(), "{line}");
    }
}
