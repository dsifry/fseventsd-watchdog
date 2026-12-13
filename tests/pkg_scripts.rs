//! Checks of the files that run as root on a user's Mac, and of
//! `scripts/assemble.sh`, which builds them.
//!
//! The uninstall helper (`pkg/uninstall-helper.sh`) is a template:
//! `assemble.sh` puts `pkg/lib/common.sh` in place of its source line and
//! adds a last line, giving the installed helper (`main "$@"`) and the
//! uninstall package's postinstall (`main --package "$3"`). The install
//! package's `pkg/preinstall.sh` and `pkg/postinstall.sh` are templates
//! too, each assembled with `main "$3"`.
//!
//! The tests run `assemble.sh` (as the user, into scratch folders) and
//! read what it builds. They never run an assembled file or a template
//! as a whole (S1). The scripts' behaviour is tested through the function
//! harness (`support::run_functions`), which copies single functions and
//! replaces every system tool with a fake (S4); order is checked by
//! reading the lines.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output};
use support::{
    Harness, OddDir, SYSTEM_TOOLS, ShellRun, calls, code_of, constant, defined_functions,
    function_body, function_text, odd_dir_prelude, only_line, read, repo_path, run_functions,
    run_functions_env,
};

const ASSEMBLE: &str = "scripts/assemble.sh";
const HELPER: &str = "pkg/uninstall-helper.sh";
const PREINSTALL: &str = "pkg/preinstall.sh";
const POSTINSTALL: &str = "pkg/postinstall.sh";
const COMMON: &str = "pkg/lib/common.sh";

/// The marker pair `assemble.sh` replaces with `common.sh`.
const MARKER_DIRECTIVE: &str = "# shellcheck source=pkg/lib/common.sh";
const MARKER_SOURCE: &str = "source \"${COMMON_SH:?only scripts/assemble.sh can build this file}\"";

/// The last lines of the two assembled forms of the helper.
const TERMINAL_LAST: &str = "main \"$@\"";
const PACKAGE_LAST: &str = "main --package \"$3\"";
/// The last line of the install package's preinstall and postinstall.
const INSTALL_PKG_LAST: &str = "main \"$3\"";

/// The first six lines of every root-run file (Global Constraints).
const PROLOGUE: [&str; 6] = [
    "#!/bin/bash -p",
    "set -euo pipefail",
    "PATH=/usr/bin:/bin:/usr/sbin:/sbin",
    "IFS=$' \\t\\n'",
    "umask 022",
    "unset CDPATH",
];

const PAGE: &str = "https://dsifry.github.io/fseventsd-watchdog/";

/// What counts as naming a next step in a package-script message.
const NEXT_STEPS: &[&str] = &[PAGE, " again", "run ", "open ", "delete it yourself"];

/// The common.sh functions the helper's uninstall uses, for the harness.
const UNINSTALL_FUNCTIONS: &[&str] = &[
    "path_exists",
    "query_job",
    "job_loaded_or_die",
    "wait_until_unloaded",
    "die_not_unloaded",
    "require_root_only_dir",
    "require_root_only_parents",
    "plan_removal",
    "planned",
    "stop_job",
    "remove_old_location",
    "forget_receipt",
];

/// The files the helper plans and removes, in order, the helper last.
const PLAN_LIST: &str = "\"${BIN_DST}\" \"${PLIST_DST}\" \"${BIN_TMP}\" \"${PLIST_TMP}\" \"${HELPER_TMP}\" \"${HELPER_DST}\"";

const FAIL_CLOSED_TEXT: &str = "fseventsd-watchdog: could not tell whether the running watchdog stopped; restart the Mac and run it again.\n";

fn scratch_dir(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("fsw-pkg-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    let dir = dir.canonicalize().expect("canonical scratch dir");
    let text = dir.to_str().expect("utf-8 path").to_owned();
    assert!(!text.contains('\''), "the path is put in single quotes");
    text
}

fn mode_of(path: &str) -> u32 {
    std::fs::metadata(path)
        .unwrap_or_else(|e| panic!("stat {path}: {e}"))
        .permissions()
        .mode()
        & 0o7777
}

/// A checkout's file is runnable by its owner and not writable by group
/// or other. (Not an exact 0755: a checkout made under umask 077 is 0700.)
fn assert_runnable_by_owner(path: &str) {
    let mode = mode_of(path);
    assert!(mode & 0o100 != 0, "{path} is executable by its owner");
    assert_eq!(mode & 0o022, 0, "{path} is writable by group/other");
}

/// Runs `assemble.sh TEMPLATE OUTPUT LAST`, as the user, with an empty
/// environment.
fn run_assemble(template: &str, output: &str, last: &str) -> Output {
    support::assert_not_root();
    Command::new(repo_path(ASSEMBLE))
        .args([template, output, last])
        .env_clear()
        .output()
        .expect("run assemble.sh")
}

/// The helper assembled with `last` into a fresh scratch folder: the
/// output path and its text.
fn assembled(name: &str, last: &str) -> (String, String) {
    assembled_from(HELPER, name, last)
}

/// `template` assembled with `last` into a fresh scratch folder: the
/// output path and its text.
fn assembled_from(template: &str, name: &str, last: &str) -> (String, String) {
    let dir = scratch_dir(name);
    let output = format!("{dir}/out");
    let run = run_assemble(repo_path(template).to_str().unwrap(), &output, last);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let text = std::fs::read_to_string(&output).expect("read assembled file");
    (output, text)
}

/// `template` with the marker pair replaced by `common.sh` minus its
/// first line, and `last` added: what `assemble.sh` must produce.
fn expected_assembly(template: &str, last: &str) -> String {
    let common = read(COMMON);
    let (_, rest) = common.split_once('\n').expect("common.sh has lines");
    let pair = format!("{MARKER_DIRECTIVE}\n{MARKER_SOURCE}\n");
    assert_eq!(template.matches(&pair).count(), 1);
    format!("{}{last}\n", template.replacen(&pair, rest, 1))
}

/// True if a code line runs `source` or `.`.
fn sources_something(text: &str) -> bool {
    text.lines().any(|line| {
        let code = code_of(line);
        let first = code.split_whitespace().next().unwrap_or("");
        first == "source" || first == "."
    })
}

#[test]
fn assemble_inlines_common_verbatim_and_appends_last_line() {
    let (output, text) = assembled("inline", TERMINAL_LAST);
    assert_eq!(text, expected_assembly(&read(HELPER), TERMINAL_LAST));
    assert_eq!(mode_of(&output), 0o755);
    assert!(!sources_something(&text));
    assert!(!std::path::Path::new(&format!("{output}.tmp")).exists());
}

#[test]
fn assemble_refuses_template_without_exactly_one_marker() {
    let template = read(HELPER);
    let pair = format!("{MARKER_DIRECTIVE}\n{MARKER_SOURCE}\n");
    let dir = scratch_dir("markers");
    let cases = [
        ("none", template.replacen(&pair, "", 1)),
        ("two", template.replacen(&pair, &format!("{pair}{pair}"), 1)),
        (
            "directive-only",
            template.replacen(&pair, &format!("{MARKER_DIRECTIVE}\n"), 1),
        ),
        (
            "source-only",
            template.replacen(&pair, &format!("{MARKER_SOURCE}\n"), 1),
        ),
        (
            "apart",
            template.replacen(
                &pair,
                &format!("{MARKER_DIRECTIVE}\n\n{MARKER_SOURCE}\n"),
                1,
            ),
        ),
    ];
    for (name, text) in cases {
        let path = format!("{dir}/{name}.sh");
        std::fs::write(&path, text).unwrap();
        let output = format!("{dir}/{name}.out");
        let run = run_assemble(&path, &output, TERMINAL_LAST);
        assert_eq!(run.status.code(), Some(1), "{name}");
        assert!(
            String::from_utf8_lossy(&run.stderr).contains("marker"),
            "{name}: {run:?}"
        );
        assert!(!std::path::Path::new(&output).exists(), "{name}");
        assert!(
            !std::path::Path::new(&format!("{output}.tmp")).exists(),
            "{name}"
        );
    }

    // A missing template.
    let output = format!("{dir}/missing.out");
    let run = run_assemble(&format!("{dir}/missing.sh"), &output, TERMINAL_LAST);
    assert_eq!(run.status.code(), Some(1));
    assert!(!run.stderr.is_empty());
    assert!(!std::path::Path::new(&output).exists());

    // A last line (or anything else) that would load a file at run time.
    for last in [". /tmp/x", "source /tmp/x", "  source x"] {
        let output = format!("{dir}/sourcing.out");
        let run = run_assemble(repo_path(HELPER).to_str().unwrap(), &output, last);
        assert_eq!(run.status.code(), Some(1), "{last}");
        assert!(!std::path::Path::new(&output).exists(), "{last}");
        assert!(
            !std::path::Path::new(&format!("{output}.tmp")).exists(),
            "{last}"
        );
    }

    // An empty OUTPUT (three arguments, one of them empty).
    let run = run_assemble(repo_path(HELPER).to_str().unwrap(), "", TERMINAL_LAST);
    assert_eq!(run.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&run.stderr).contains("OUTPUT must not be empty"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs `assemble.sh` with exactly `args`, as the user, with an empty
/// environment.
fn run_assemble_args(args: &[&str]) -> Output {
    support::assert_not_root();
    Command::new(repo_path(ASSEMBLE))
        .args(args)
        .env_clear()
        .output()
        .expect("run assemble.sh")
}

#[test]
fn assemble_refuses_a_wrong_argument_count() {
    let dir = scratch_dir("argc");
    let output = format!("{dir}/out");
    let template = repo_path(HELPER).to_str().unwrap().to_owned();
    let usage = "assemble.sh: usage: scripts/assemble.sh TEMPLATE OUTPUT LAST_LINE\n";
    for args in [
        vec![],
        vec![template.as_str()],
        vec![template.as_str(), output.as_str()],
        vec![template.as_str(), output.as_str(), TERMINAL_LAST, "x"],
    ] {
        let run = run_assemble_args(&args);
        assert_eq!(run.status.code(), Some(1), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&run.stderr), usage, "{args:?}");
        assert!(!std::path::Path::new(&output).exists(), "{args:?}");
        assert!(!std::path::Path::new(&format!("{output}.tmp")).exists());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn assemble_accepts_only_the_three_main_lines() {
    // The two forms of the helper (spec §4) and the install package's
    // preinstall/postinstall (`main "$3"`), and nothing else: a last
    // line is never a place to add code.
    for last in [TERMINAL_LAST, PACKAGE_LAST, INSTALL_PKG_LAST] {
        let (output, text) = assembled("last-ok", last);
        assert!(text.ends_with(&format!("\n{last}\n")), "{last}");
        assert_eq!(mode_of(&output), 0o755);
    }
    let dir = scratch_dir("last-refused");
    for last in [
        "main \"$@\"; . /tmp/x",
        "builtin source /tmp/x",
        "command . /tmp/x",
        "main",
        "main \"$@\" ",
        " main \"$@\"",
        "main --package \"$3\"x",
        "main --package \"$1\"",
        "main \"$1\"",
        "main \"$2\"",
        "main \"$3\" ",
        "main \"$3\"; . /tmp/x",
        "main \"$@\"\nsource /tmp/x",
        "",
    ] {
        let output = format!("{dir}/out");
        let run = run_assemble(repo_path(HELPER).to_str().unwrap(), &output, last);
        assert_eq!(run.status.code(), Some(1), "{last:?}");
        assert!(
            String::from_utf8_lossy(&run.stderr).contains("LAST_LINE must be"),
            "{last:?}: {run:?}"
        );
        assert!(!std::path::Path::new(&output).exists(), "{last:?}");
        assert!(
            !std::path::Path::new(&format!("{output}.tmp")).exists(),
            "{last:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn assemble_refuses_common_without_its_shell_directive() {
    // assemble.sh drops common.sh's first line, so that line must be the
    // shellcheck shell directive and nothing else. It finds common.sh
    // from its own location, so a copy of it runs here beside a scratch
    // common.sh.
    let common = read(COMMON);
    let (first, rest) = common.split_once('\n').expect("common.sh has lines");
    assert_eq!(first, "# shellcheck shell=bash");
    let dir = scratch_dir("common-line1");
    let cases = [
        ("exact", common.clone(), true),
        (
            "other-directive",
            format!("# shellcheck shell=sh\n{rest}"),
            false,
        ),
        ("code-first", format!("readonly X=1\n{common}"), false),
        ("blank-first", format!("\n{common}"), false),
        ("trailing-space", format!("{first} \n{rest}"), false),
        ("missing", rest.to_owned(), false),
    ];
    for (name, text, ok) in cases {
        let root = format!("{dir}/{name}");
        std::fs::create_dir_all(format!("{root}/scripts")).unwrap();
        std::fs::create_dir_all(format!("{root}/pkg/lib")).unwrap();
        let copy = format!("{root}/scripts/assemble.sh");
        std::fs::write(&copy, read(ASSEMBLE)).unwrap();
        std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(format!("{root}/pkg/lib/common.sh"), text).unwrap();
        let output = format!("{root}/out");
        support::assert_not_root();
        let run = Command::new(&copy)
            .args([repo_path(HELPER).to_str().unwrap(), &output, TERMINAL_LAST])
            .env_clear()
            .output()
            .expect("run the copy of assemble.sh");
        let built = std::path::Path::new(&output).exists();
        if ok {
            assert_eq!(run.status.code(), Some(0), "{name}: {run:?}");
            assert!(built, "{name}");
        } else {
            assert_eq!(run.status.code(), Some(1), "{name}: {run:?}");
            assert!(
                String::from_utf8_lossy(&run.stderr).contains("# shellcheck shell=bash"),
                "{name}: {run:?}"
            );
            assert!(!built, "{name}");
            assert!(!std::path::Path::new(&format!("{output}.tmp")).exists());
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The rules every script here follows: no system tool by bare name, no
/// `eval`/`curl`, and (unless `allow_dollar` says which line may) no
/// unquoted expansion but the root prefix.
fn assert_absolute_tools(name: &str, text: &str, allow_dollar: &[&str]) {
    for (i, line) in text.lines().enumerate() {
        let code = code_of(line);
        for token in code.split(|c: char| c.is_whitespace() || "();|&!{}".contains(c)) {
            assert!(
                !SYSTEM_TOOLS.contains(&token),
                "{name}:{}: `{token}` must be called by absolute path",
                i + 1
            );
            assert!(
                token != "eval" && token != "curl",
                "{name}:{}: `{token}` is not allowed",
                i + 1
            );
        }
        if !allow_dollar.contains(&line) {
            assert!(
                !code.replace("${AS_ROOT:+}", "").contains('$'),
                "{name}:{}: unquoted expansion in `{line}`",
                i + 1
            );
        }
    }
    assert!(!text.contains("curl"), "{name} must not mention curl");
    assert!(!text.contains("eval"), "{name} must not mention eval");
}

#[test]
fn assemble_is_strict_and_uses_absolute_tools() {
    let text = read(ASSEMBLE);
    assert!(text.starts_with("#!/bin/bash\n"));
    assert_runnable_by_owner(repo_path(ASSEMBLE).to_str().unwrap());
    let first_code = text
        .lines()
        .position(|line| !code_of(line).trim().is_empty())
        .expect("script has code")
        + 1;
    assert_eq!(only_line(&text, "set -euo pipefail"), first_code);
    assert!(!sources_something(&text));
    assert_absolute_tools(ASSEMBLE, &text, &[]);
    // It refuses to run as root, before it reads or writes anything.
    let refusal = only_line(&text, "if [ \"${EUID}\" -eq 0 ]; then");
    let first_tool = text
        .lines()
        .position(|line| code_of(line).contains("/bin/"))
        .expect("uses tools")
        + 1;
    assert!(refusal < first_tool);
    assert!(
        text.lines()
            .nth(refusal)
            .unwrap()
            .trim_start()
            .starts_with("die \""),
        "the refusal stops the script"
    );
}

#[test]
fn assemble_passes_shellcheck() {
    support::shellcheck(&[ASSEMBLE]);
}

#[test]
fn helper_forms_differ_only_in_last_line() {
    let (_, terminal) = assembled("form-terminal", TERMINAL_LAST);
    let (_, package) = assembled("form-package", PACKAGE_LAST);
    let terminal: Vec<&str> = terminal.lines().collect();
    let package: Vec<&str> = package.lines().collect();
    assert_eq!(terminal.len(), package.len());
    let last = terminal.len() - 1;
    assert_eq!(terminal[..last], package[..last]);
    assert_eq!(terminal[last], TERMINAL_LAST);
    assert_eq!(package[last], PACKAGE_LAST);
}

#[test]
fn root_run_files_start_with_the_prologue() {
    let (terminal_path, terminal) = assembled("prologue-terminal", TERMINAL_LAST);
    let (package_path, package) = assembled("prologue-package", PACKAGE_LAST);
    for (name, text) in [
        (HELPER, read(HELPER)),
        ("terminal", terminal),
        ("package", package),
    ] {
        let first: Vec<&str> = text.lines().take(6).collect();
        assert_eq!(first, PROLOGUE, "{name}");
    }
    for path in [
        repo_path(HELPER).to_str().unwrap(),
        &terminal_path,
        &package_path,
    ] {
        assert_runnable_by_owner(path);
    }
}

#[test]
fn root_run_files_use_absolute_tools() {
    let (_, terminal) = assembled("tools", TERMINAL_LAST);
    // The IFS line of the prologue is the one `$'...'` on purpose.
    assert_absolute_tools(HELPER, &read(HELPER), &[PROLOGUE[3]]);
    assert_absolute_tools("assembled helper", &terminal, &[PROLOGUE[3]]);
    for template in [PREINSTALL, POSTINSTALL] {
        let (_, text) = assembled_from(template, "tools-install", INSTALL_PKG_LAST);
        assert_absolute_tools(template, &read(template), &[PROLOGUE[3]]);
        assert_absolute_tools(template, &text, &[PROLOGUE[3]]);
    }
}

/// Runs `tail` with the helper's definitions, the common.sh functions
/// its uninstall uses, `extra` from the helper, and `prelude`.
fn run_helper(extra: &[&str], prelude: &str, tail: &str) -> ShellRun {
    let spec = Harness {
        defs_from: HELPER,
        functions: UNINSTALL_FUNCTIONS,
        from: COMMON,
        extra,
        prelude,
    };
    run_functions(&spec, tail)
}

/// The lines of a run's stderr that are messages, not records of fake
/// calls.
fn messages(err: &str) -> Vec<&str> {
    err.lines()
        .filter(|line| {
            !["stat ", "rm ", "launchctl ", "pkgutil ", "sudo "]
                .iter()
                .any(|record| line.starts_with(record))
        })
        .collect()
}

/// The paths the fake rm was asked to remove, in order.
fn rm_calls(err: &str) -> Vec<&str> {
    err.lines()
        .filter_map(|line| line.strip_prefix("rm -f "))
        .collect()
}

#[test]
fn helper_chooses_mode_only_from_arguments() {
    let run = |args: &str| {
        run_helper(
            &["choose_mode"],
            "",
            &format!("choose_mode {args}\necho \"${{mode}} ${{volume:-}}\""),
        )
    };
    let terminal = run("");
    assert_eq!(
        (terminal.code, terminal.out.as_str()),
        (Some(0), "terminal \n"),
        "{terminal:?}"
    );
    let package = run("--package /");
    assert_eq!(
        (package.code, package.out.as_str()),
        (Some(0), "package /\n"),
        "{package:?}"
    );
    // Package mode asks the user to open the uninstaller again.
    let again = run_helper(
        &["choose_mode"],
        "",
        "choose_mode --package /\necho \"${AGAIN}\"",
    );
    assert_eq!(again.out, "open the uninstaller again\n");

    for (args, first) in [
        ("--package", "--package"),
        ("--help", "--help"),
        ("-x", "-x"),
        ("--package / extra", "--package"),
        ("terminal", "terminal"),
        ("''", ""),
    ] {
        let refused = run(args);
        assert_eq!(refused.code, Some(2), "{args}: {refused:?}");
        assert_eq!(refused.out, "", "{args}");
        assert_eq!(
            refused.err,
            format!("fseventsd-watchdog: unknown option {first}; run it with no options.\n"),
            "{args}"
        );
    }

    // Never from the script's own name or location or the environment.
    let template = read(HELPER);
    for needle in ["$0", "BASH_SOURCE", "dirname", "INSTALLER_"] {
        assert!(!template.contains(needle), "{needle}");
    }
    let (_, terminal) = assembled("mode", TERMINAL_LAST);
    for line in terminal.lines() {
        let code = code_of(line);
        for needle in ["$0", "BASH_SOURCE", "dirname", "INSTALLER_"] {
            assert!(!code.contains(needle), "{line}");
        }
    }
}

#[test]
fn helper_refuses_without_root() {
    let run = run_helper(&["require_euid_0"], "", "require_euid_0\necho reached");
    assert_eq!(run.code, Some(1), "{run:?}");
    assert_eq!(run.out, "");
    assert_eq!(
        run.err,
        "fseventsd-watchdog: run this with sudo, for example `sudo /Library/PrivilegedHelperTools/fseventsd-watchdog-uninstall`.\n"
    );
}

#[test]
fn helper_volume_refusal_is_pinned() {
    let body = function_body(&read(HELPER), "main");
    assert_eq!(
        body.lines()
            .filter(|line| *line
                == "    die \"this package removes fseventsd-watchdog only from the startup disk; open it again and choose the startup disk.\"")
            .count(),
        1,
        "{body}"
    );
}

#[test]
fn helper_refusal_names_a_next_step() {
    let dir = scratch_dir("refusal");
    let file = format!("{dir}/fseventsd-watchdog");
    std::fs::write(&file, "x").unwrap();
    let odd = OddDir {
        path: &dir,
        stat: Some("501 755 Directory"),
        acl: None,
    };
    let run = run_helper(
        &[],
        &odd_dir_prelude(Some(&odd)),
        &format!("plan_removal '{file}'\necho reached"),
    );
    assert_eq!(run.code, Some(1), "{run:?}");
    assert!(
        run.err.ends_with(&format!(
            "; nothing was stopped or removed; see {PAGE}#uninstall for what to do\n"
        )),
        "{run:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The lines outside any function body: the prologue, constants and
/// globals (also inside common.sh's `{ ... }` group), and the last line.
/// Comments and blank lines are left out.
fn top_level_lines(text: &str) -> Vec<&str> {
    let mut in_function = false;
    let mut found = Vec::new();
    for line in text.lines() {
        if in_function {
            if line == "}" {
                in_function = false;
            }
            continue;
        }
        if line.ends_with("() {") && !line.starts_with(' ') {
            in_function = true;
            continue;
        }
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        found.push(line);
    }
    found
}

/// True for `NAME=value` or `readonly NAME=value` with a plain value:
/// text in double quotes with no expansion, or a bare word with no
/// special character.
fn is_plain_assignment(line: &str) -> bool {
    let line = line.strip_prefix("readonly ").unwrap_or(line);
    let Some((name, value)) = line.split_once('=') else {
        return false;
    };
    let plain_name =
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let plain_value = match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(inner) => !inner.contains(['"', '$', '`', '\\']),
        None => value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./:".contains(c)),
    };
    plain_name && plain_value
}

#[test]
fn helper_package_mode_checks_the_volume_before_any_change() {
    // In main, the volume check comes before anything is changed.
    let template = read(HELPER);
    let main_body = function_body(&template, "main");
    let main: Vec<&str> = main_body.lines().collect();
    let at = |needle: &str| {
        let found: Vec<usize> = (0..main.len())
            .filter(|&i| main[i].contains(needle))
            .collect();
        assert_eq!(found.len(), 1, "{needle}");
        found[0]
    };
    assert_eq!(main[0].trim(), "choose_mode \"$@\"");
    assert_eq!(main[1].trim(), "require_euid_0");
    let check = at("\"${volume}\" != \"/\"");
    assert_eq!(
        main[check].trim(),
        "if [ \"${mode}\" = \"package\" ] && [ \"${volume}\" != \"/\" ]; then"
    );
    assert!(check < at("uninstall_everything"));
    assert_eq!(main.last().unwrap().trim(), "uninstall_everything");

    for (last, form) in [(TERMINAL_LAST, "terminal"), (PACKAGE_LAST, "package")] {
        let (_, text) = assembled(&format!("top-{form}"), last);
        // Top-level code is only the prologue, constants, globals,
        // common.sh's group braces, and the final main line.
        let top = top_level_lines(&text);
        let (final_line, rest) = top.split_last().unwrap();
        assert_eq!(*final_line, last);
        for line in rest {
            assert!(
                PROLOGUE[1..].contains(line)
                    || *line == "{"
                    || *line == "}"
                    || is_plain_assignment(line),
                "{form}: top-level `{line}`"
            );
        }
        // Only uninstall_everything stops, removes or forgets.
        for (_, name) in defined_functions(&text) {
            if name == "uninstall_everything" {
                continue;
            }
            let body = body_of(&text, &name);
            for effect in [
                "stop_job",
                "forget_receipt",
                "remove_old_location",
                "uninstall_everything",
            ] {
                if effect == "uninstall_everything" && name == "main" {
                    continue;
                }
                assert!(!calls(&body, effect), "{form}: {name} calls {effect}");
            }
        }
    }
    // In the helper's own functions, only uninstall_everything runs rm.
    for (_, name) in defined_functions(&template) {
        let body = function_body(&template, &name);
        let has_rm = body.lines().any(|l| code_of(l).contains("/bin/rm"));
        assert_eq!(has_rm, name == "uninstall_everything", "{name}");
    }
}

#[test]
fn helper_removes_itself_last_keeps_log_and_lock() {
    let template = read(HELPER);
    let body = function_body(&template, "uninstall_everything");
    let plan = only_line(&body, "plan_removal ");
    assert_eq!(
        body.lines().nth(plan - 1).unwrap().trim(),
        format!("plan_removal {PLAN_LIST}")
    );
    // The removal loop and the summary loop walk the same list.
    let loops: Vec<&str> = body
        .lines()
        .filter(|l| l.trim_start().starts_with("for path in "))
        .collect();
    assert_eq!(loops.len(), 2);
    for line in loops {
        assert_eq!(line.trim(), format!("for path in {PLAN_LIST}; do"));
    }
    assert!(PLAN_LIST.ends_with("\"${HELPER_DST}\""));

    // rm never names the log or the lock folder.
    let (_, text) = assembled("keeps", TERMINAL_LAST);
    for line in text.lines().filter(|l| code_of(l).contains("/bin/rm")) {
        for kept in ["LOG_FILE", "LOCK_DIR"] {
            assert!(!line.contains(kept), "{line}");
        }
    }
    // The only rm in the helper's own code removes the loop's path.
    let rms: Vec<&str> = body
        .lines()
        .filter(|l| code_of(l).contains("/bin/rm"))
        .collect();
    assert_eq!(
        rms.iter().map(|l| l.trim()).collect::<Vec<_>>(),
        ["${AS_ROOT:+\"$AS_ROOT\"} /bin/rm -f \"${path}\" || true"]
    );
    // The comment about removing the running helper.
    assert!(body.contains("bash keeps reading the file it"), "{body}");
}

#[test]
fn helper_calls_remove_old_location_after_stop_job() {
    let body = function_body(&read(HELPER), "uninstall_everything");
    let lines: Vec<&str> = body.lines().collect();
    let at = |exact: &str| {
        let found: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].trim() == exact)
            .collect();
        assert_eq!(found.len(), 1, "{exact}");
        found[0]
    };
    let plan = at(&format!("plan_removal {PLAN_LIST}"));
    let stop = at(
        "stop_job \"Nothing was changed.\" \"The watchdog may have been stopped just now; no files were removed.\" \"no files were removed\"",
    );
    let removal = (0..lines.len())
        .find(|&i| lines[i].trim_start().starts_with("for path in "))
        .unwrap();
    let done = (removal..lines.len())
        .find(|&i| lines[i] == "  done")
        .unwrap();
    let old = at("remove_old_location");
    let forget = at("forget_receipt");
    assert!(plan < stop && stop < removal && removal < done && done < old && old < forget);
}

/// The segments of a line that start a command: split at `;`, `&&`,
/// `||`, `|` and `$(`, with leading keywords and the root prefix taken
/// off.
fn command_words(line: &str) -> Vec<String> {
    let mut segments = vec![line.to_owned()];
    for sep in ["$(", "&&", "||", ";", "|"] {
        segments = segments
            .iter()
            .flat_map(|s| s.split(sep).map(str::to_owned).collect::<Vec<_>>())
            .collect();
    }
    segments
        .into_iter()
        .map(|segment| {
            let mut s = segment.trim().to_owned();
            loop {
                let before = s.clone();
                for prefix in [
                    "if ",
                    "then ",
                    "elif ",
                    "while ",
                    "until ",
                    "! ",
                    "do ",
                    "${AS_ROOT:+\"$AS_ROOT\"} ",
                ] {
                    if let Some(rest) = s.strip_prefix(prefix) {
                        s = rest.trim_start().to_owned();
                    }
                }
                if s == before {
                    break;
                }
            }
            s
        })
        .collect()
}

#[test]
fn helper_never_runs_installed_files() {
    assert_eq!(
        command_words("if ! ${AS_ROOT:+\"$AS_ROOT\"} \"${BIN_DST}\" --check; then"),
        ["\"${BIN_DST}\" --check", "then"]
    );
    for (last, form) in [(TERMINAL_LAST, "terminal"), (PACKAGE_LAST, "package")] {
        let (_, text) = assembled(&format!("runs-{form}"), last);
        for line in text.lines() {
            if line.trim_start().starts_with('#') {
                continue;
            }
            for word in command_words(line) {
                for installed in ["\"${HELPER_DST}\"", "\"${BIN_DST}\"", "/Library/"] {
                    assert!(!word.starts_with(installed), "{form}: {line}");
                }
            }
        }
    }
}

/// The prelude for `forget_receipt` runs.
fn receipt_prelude(as_root: &str, pkg_info: u8, forget: u8, output: &str) -> String {
    assert!(!output.contains('"'));
    format!(
        "AS_ROOT=\"{as_root}\"\nPKGINFO_STATUS={pkg_info}\nFORGET_STATUS={forget}\nFORGET_OUTPUT=\"{output}\""
    )
}

#[test]
fn forget_receipt_ignores_no_receipt() {
    let run = |prelude: String| run_helper(&[], &prelude, "forget_receipt\necho returned");
    let forgetting = "fseventsd-watchdog: forgetting the installer receipt test.pkg.id\n";
    let both = "pkgutil --pkg-info test.pkg.id\npkgutil --forget test.pkg.id\n";

    // No receipt (a source install): silent, no --forget, no sudo.
    for as_root in ["", "fake_sudo"] {
        let r = run(receipt_prelude(as_root, 1, 0, ""));
        assert_eq!(r.code, Some(0), "{r:?}");
        assert_eq!(r.out, "returned\n");
        assert_eq!(r.err, "pkgutil --pkg-info test.pkg.id\n");
    }

    // The receipt went away in between: only the step.
    let r = run(receipt_prelude(
        "",
        0,
        1,
        "No receipt for 'test.pkg.id' found at '/'.",
    ));
    assert_eq!(
        (r.code, r.out.as_str(), r.err.as_str()),
        (Some(0), &*format!("{forgetting}returned\n"), both)
    );

    // Forgotten.
    let r = run(receipt_prelude("", 0, 0, ""));
    assert_eq!(
        (r.code, r.out.as_str(), r.err.as_str()),
        (Some(0), &*format!("{forgetting}returned\n"), both)
    );

    // Any other failure: one line, and the uninstall goes on.
    let r = run(receipt_prelude("", 0, 1, "pkgutil: permission denied"));
    assert_eq!(r.code, Some(0), "{r:?}");
    assert_eq!(
        r.out,
        format!(
            "{forgetting}fseventsd-watchdog: could not forget the installer receipt test.pkg.id (pkgutil: permission denied); this is harmless, and pkgutil --forget test.pkg.id retries it\nreturned\n"
        )
    );
    assert_eq!(r.err, both);

    // With the sudo prefix, --forget goes through it (and --pkg-info
    // did not).
    let r = run(receipt_prelude("fake_sudo", 0, 1, "pkgutil: nope"));
    assert_eq!(r.code, Some(0), "{r:?}");
    assert!(
        r.out
            .contains("(sudo fake_pkgutil --forget test.pkg.id\npkgutil: nope)"),
        "{r:?}"
    );
    assert_eq!(r.err, both);
}

#[test]
fn forget_receipt_sets_receipt_forgotten_only_when_it_forgot() {
    let tail = "forget_receipt\necho \"forgotten=${receipt_forgotten}\"";
    for (pkg_info, forget, output, expected) in [
        // No receipt: nothing to forget.
        (1, 0, "", "forgotten=0\n"),
        // Forgotten.
        (0, 0, "", "forgotten=1\n"),
        // The receipt went away in between.
        (
            0,
            1,
            "No receipt for 'test.pkg.id' found at '/'.",
            "forgotten=0\n",
        ),
        // Any other failure.
        (0, 1, "pkgutil: permission denied", "forgotten=0\n"),
    ] {
        let r = run_helper(&[], &receipt_prelude("", pkg_info, forget, output), tail);
        assert_eq!(r.code, Some(0), "{r:?}");
        assert!(r.out.ends_with(expected), "{pkg_info} {forget}: {r:?}");
    }
}

/// Scratch stand-ins for every path the helper's uninstall touches.
struct Installed {
    dir: String,
    /// In plan order: BIN_DST, PLIST_DST, BIN_TMP, PLIST_TMP,
    /// HELPER_TMP, HELPER_DST.
    files: [String; 6],
    old_dst: String,
    old_tmp: String,
    log: String,
    lock: String,
}

fn installed(name: &str) -> Installed {
    let dir = scratch_dir(name);
    let file = |n: &str| format!("{dir}/{n}");
    Installed {
        files: [
            file("fseventsd-watchdog"),
            file("local.fseventsd-watchdog.plist"),
            file(".fseventsd-watchdog.new"),
            file(".local.fseventsd-watchdog.new"),
            file(".fseventsd-watchdog-uninstall.new"),
            file("fseventsd-watchdog-uninstall"),
        ],
        old_dst: file("old-fseventsd-watchdog"),
        old_tmp: file("old-.fseventsd-watchdog.new"),
        log: file("fseventsd-watchdog.log"),
        lock: file("lock-dir"),
        dir,
    }
}

impl Installed {
    fn prelude(&self, statuses: &str, extra: &str) -> String {
        let [bin, plist, bin_tmp, plist_tmp, helper_tmp, helper] = &self.files;
        format!(
            "readonly BIN_DST='{bin}'\nreadonly PLIST_DST='{plist}'\nreadonly BIN_TMP='{bin_tmp}'\nreadonly PLIST_TMP='{plist_tmp}'\nreadonly HELPER_TMP='{helper_tmp}'\nreadonly HELPER_DST='{helper}'\nreadonly OLD_BIN_DST='{}'\nreadonly OLD_BIN_TMP='{}'\nreadonly LOG_FILE='{}'\nreadonly LOCK_DIR='{}'\nreadonly UNLOAD_WAIT_SECONDS=2\nFSW_SCRATCH='{}'\nstatuses=({statuses})\n{extra}",
            self.old_dst, self.old_tmp, self.log, self.lock, self.dir
        )
    }

    fn create_all(&self) {
        for file in &self.files {
            std::fs::write(file, "x").unwrap();
        }
    }

    fn run(&self, statuses: &str, extra: &str) -> ShellRun {
        run_helper(
            &["uninstall_everything"],
            &self.prelude(statuses, extra),
            "uninstall_everything\necho finished",
        )
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn uninstall_with_nothing_installed_succeeds() {
    let inst = installed("nothing");
    let run = inst.run("113", "");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(
        run.out,
        "fseventsd-watchdog: checking that only root can change the folders the installed files are in\nfseventsd-watchdog: nothing to remove: fseventsd-watchdog is not installed\nfinished\n"
    );
    assert!(rm_calls(&run.err).is_empty(), "{run:?}");
    assert!(!run.err.contains("--forget"), "{run:?}");
    assert!(messages(&run.err).is_empty(), "{run:?}");
}

#[test]
fn helper_summary_with_only_a_receipt_says_it_was_forgotten() {
    // A receipt with no files (the files were removed some other way):
    // forgetting it is the one change, and the summary says so instead
    // of "not installed".
    let inst = installed("receipt-only");
    let run = inst.run("113", "PKGINFO_STATUS=0");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(
        run.out,
        "fseventsd-watchdog: checking that only root can change the folders the installed files are in\n\
         fseventsd-watchdog: forgetting the installer receipt test.pkg.id\n\
         fseventsd-watchdog: forgot the installer receipt\n\
         finished\n"
    );
    assert!(messages(&run.err).is_empty(), "{run:?}");
}

#[test]
fn helper_summary_with_an_old_copy_left_does_not_say_not_installed() {
    // An old copy that was left in place (here: not a plain file) is
    // still a copy; the summary must not say it is not installed.
    // remove_old_location has already said why it was left.
    let inst = installed("old-left");
    std::fs::create_dir(&inst.old_dst).unwrap();
    let run = inst.run("113", "");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(
        run.out,
        format!(
            "fseventsd-watchdog: checking that only root can change the folders the installed files are in\n\
             fseventsd-watchdog: left {} in place: it is not a plain file; it is not running, so delete it yourself if you want it gone\n\
             fseventsd-watchdog: nothing removed\n\
             finished\n",
            inst.old_dst
        )
    );
    assert!(rm_calls(&run.err).is_empty(), "{run:?}");
    // The same for the old temporary name.
    std::fs::remove_dir(&inst.old_dst).unwrap();
    std::fs::create_dir(&inst.old_tmp).unwrap();
    let run = inst.run("113", "");
    assert!(
        run.out
            .ends_with("fseventsd-watchdog: nothing removed\nfinished\n"),
        "{run:?}"
    );
}

#[test]
fn helper_summary_counts_old_copy_removal() {
    let inst = installed("old-copy");
    std::fs::write(&inst.old_dst, "old").unwrap();
    let run = inst.run("113", "");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(
        run.out
            .contains(&format!("removing the old copy {}", inst.old_dst)),
        "{run:?}"
    );
    assert!(!run.out.contains("nothing to remove"), "{run:?}");
    assert_eq!(rm_calls(&run.err), [inst.old_dst.as_str()]);
    assert!(!std::path::Path::new(&inst.old_dst).exists());
}

#[test]
fn uninstall_reports_a_stopped_job_even_with_no_files() {
    let inst = installed("stopped");
    let run = inst.run("0 113", "");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(
        run.out
            .contains("fseventsd-watchdog: stopped the running watchdog\n"),
        "{run:?}"
    );
    assert!(!run.out.contains("nothing to remove"), "{run:?}");
}

#[test]
fn helper_still_there_names_a_next_step() {
    let inst = installed("still-there");
    let bin = &inst.files[0];
    std::fs::write(bin, "x").unwrap();
    let run = inst.run("113", &format!("RM_LEAVE='{bin}'"));
    assert_eq!(run.code, Some(1), "{run:?}");
    assert_eq!(
        messages(&run.err),
        [format!(
            "fseventsd-watchdog: {bin} is still there after removing it; restart the Mac and run it again, or see {PAGE}#uninstall"
        )]
    );
    assert!(!run.out.contains("finished"));
}

#[test]
fn uninstall_everything_removes_planned_files_and_fails_closed() {
    let inst = installed("all");
    inst.create_all();
    std::fs::write(&inst.log, "log").unwrap();
    std::fs::create_dir(&inst.lock).unwrap();
    let run = inst.run("113", "");
    assert_eq!(run.code, Some(0), "{run:?}");
    let expected: Vec<&str> = inst.files.iter().map(String::as_str).collect();
    assert_eq!(rm_calls(&run.err), expected, "helper last");
    for file in &inst.files {
        assert!(!std::path::Path::new(file).exists(), "{file}");
        assert!(
            run.out
                .contains(&format!("fseventsd-watchdog: removed {file}\n")),
            "{run:?}"
        );
    }
    // The log and the lock folder are kept, and the summary says why.
    assert!(std::path::Path::new(&inst.log).exists());
    assert!(std::path::Path::new(&inst.lock).exists());
    assert!(run.out.contains(&format!(
        "fseventsd-watchdog: kept the log {}: delete it yourself if you no longer want it\n",
        inst.log
    )));
    assert!(run.out.contains(&format!(
        "fseventsd-watchdog: kept the lock folder {}: macOS clears it at the next restart, and it does not get in the way of installing again\n",
        inst.lock
    )));
    assert!(!run.out.contains("nothing to remove"));
    assert!(messages(&run.err).is_empty(), "{run:?}");

    // launchd gives no clear answer: stop before removing anything.
    inst.create_all();
    let run = inst.run("5", "");
    assert_eq!(run.code, Some(1), "{run:?}");
    assert_eq!(messages(&run.err).join("\n") + "\n", FAIL_CLOSED_TEXT);
    assert!(rm_calls(&run.err).is_empty(), "{run:?}");
    for file in &inst.files {
        assert!(std::path::Path::new(file).exists(), "{file}");
    }
}

#[test]
fn root_run_files_pass_shellcheck() {
    let (terminal, _) = assembled("shellcheck-terminal", TERMINAL_LAST);
    let (package, _) = assembled("shellcheck-package", PACKAGE_LAST);
    support::shellcheck(&[HELPER, &terminal, &package]);
}

/// The body of the function `name` (exactly `name() {`), without that
/// line.
fn body_of(text: &str, name: &str) -> String {
    let whole = function_text(text, name);
    whole
        .split_once('\n')
        .expect("function has lines")
        .1
        .to_owned()
}

/// The text of every `die "..."` in `body`.
fn die_messages(body: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in body.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        for (at, _) in line.match_indices("die \"") {
            let before = line[..at].chars().last();
            if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            let rest = &line[at + "die \"".len()..];
            found.push(rest[..rest.rfind('"').expect("closing quote")].to_owned());
        }
    }
    found
}

/// The functions `start` reaches in `text`, itself included.
fn reached_functions(text: &str, start: &str) -> Vec<String> {
    let defined: Vec<String> = defined_functions(text)
        .into_iter()
        .map(|(_, n)| n)
        .collect();
    let mut reached = vec![start.to_owned()];
    let mut i = 0;
    while i < reached.len() {
        let body = body_of(text, &reached[i]);
        for name in &defined {
            if !reached.contains(name) && calls(&body, name) {
                reached.push(name.clone());
            }
        }
        i += 1;
    }
    reached
}

fn names_next_step(text: &str) -> bool {
    NEXT_STEPS.iter().any(|step| text.contains(step))
}

#[test]
fn package_script_messages_name_a_next_step() {
    for (name, template, last) in [
        ("uninstall postinstall", HELPER, PACKAGE_LAST),
        ("preinstall", PREINSTALL, INSTALL_PKG_LAST),
        ("postinstall", POSTINSTALL, INSTALL_PKG_LAST),
    ] {
        let (_, text) = assembled_from(template, &format!("messages-{name}"), last);
        let refusal = constant(&text, "REFUSAL");
        assert!(names_next_step(&refusal), "{name}: REFUSAL");
        let agains: Vec<&str> = text
            .lines()
            .map(|l| l.trim_start())
            .map(|l| l.strip_prefix("readonly ").unwrap_or(l))
            .filter_map(|l| l.strip_prefix("AGAIN=\""))
            .map(|v| v.strip_suffix('"').expect("quoted"))
            .collect();
        assert!(!agains.is_empty());
        for again in &agains {
            assert!(names_next_step(again), "{name}: AGAIN={again}");
        }
        let fail_closed = function_body(&text, "fail_closed");
        assert!(
            fail_closed.contains("restart the Mac and %s.\\n' \"${AGAIN}\""),
            "{fail_closed}"
        );

        let reached = reached_functions(&text, "main");
        assert!(reached.contains(&"require_root_only_dir".to_owned()));
        assert!(
            !reached.contains(&"require_plain_file".to_owned()),
            "{name}: require_plain_file is a source-route check"
        );
        let mut checked = 0;
        for function in &reached {
            for message in die_messages(&body_of(&text, function)) {
                let ok = names_next_step(&message)
                    || message.ends_with("${REFUSAL}")
                    || message.ends_with("${AGAIN}");
                assert!(ok, "{name}: {function}: {message}");
                checked += 1;
            }
        }
        assert!(checked >= 8, "{name}: only {checked} messages found");
    }
}

// The install package's preinstall and postinstall (spec §3). Both are
// templates assembled with the last line `main "$3"`; like the helper,
// they are only read and run function by function, never as a whole.

/// The refusal ending of every preinstall folder check.
const INSTALL_REFUSAL_END: &str = "; it is not safe to install there; see https://dsifry.github.io/fseventsd-watchdog/#install-failed\n";

const INSTALL_FAIL_CLOSED: &str = "fseventsd-watchdog: could not tell whether the running watchdog stopped; restart the Mac and open the installer again.\n";

const VOLUME_REFUSAL: &str = "fseventsd-watchdog: this package installs only on the startup disk; open it again and install on the startup disk.\n";

const BOOTSTRAP_FAILED: &str = "fseventsd-watchdog: macOS did not start the watchdog. If you turned it off in System Settings > General > Login Items & Extensions, turn it on and open this installer again.\n";

const CHECK_WARNING: &str = "fseventsd-watchdog: warning: the health check did not say OK; the watchdog is installed and running, so see https://dsifry.github.io/fseventsd-watchdog/#check for what to do.\n";

/// The health check, run with a clean environment and the constant path.
const CHECK_COMMAND: &str = "/usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin \"${BIN_DST}\" --check 2>&1 | /usr/bin/awk '{ print \"fseventsd-watchdog: check: \" $0 }'";

/// The volume check that starts both scripts' `main`.
const VOLUME_CHECK: &str = "  if [ \"${1}\" != \"/\" ]; then";

/// `launchctl print` statuses that are no answer (neither 0 nor 113);
/// the same list as `tests/scripts.rs`.
const UNCLEAR_STATUSES: &[u8] = &[1, 2, 3, 5, 37, 64, 112, 114, 125, 126, 127, 137, 143, 255];

/// The common.sh functions the preinstall uses, for the harness.
const PREINSTALL_FUNCTIONS: &[&str] = &[
    "path_exists",
    "query_job",
    "job_loaded_or_die",
    "wait_until_unloaded",
    "die_not_unloaded",
    "require_root_only_dir",
    "require_root_only_parents",
    "require_file_or_absent",
    "plan_removal",
    "planned",
    "stop_job",
];

/// The common.sh functions the postinstall uses, for the harness.
const POSTINSTALL_FUNCTIONS: &[&str] = &[
    "path_exists",
    "require_root_only_dir",
    "require_root_only_parents",
    "start_job_and_wait_for_start_line",
    "remove_old_location",
];

/// Prints every launchctl call on the way out, even after a `die`, so a
/// test can tell there was none (`query_job` hides the fake's stderr
/// record of `print`).
const LAUNCHCTL_TRAP: &str = r#"trap 'printf "launchctl_log=<%s>\n" "${launchctl_log}"' EXIT"#;

/// Scratch stand-ins for the folders and files the preinstall checks.
struct InstallTarget {
    dir: String,
    bin_dir: String,
    plist_dir: String,
    bin: String,
    helper: String,
    plist: String,
}

fn install_target(name: &str) -> InstallTarget {
    let dir = scratch_dir(name);
    let bin_dir = format!("{dir}/PrivilegedHelperTools");
    let plist_dir = format!("{dir}/LaunchDaemons");
    std::fs::create_dir(&bin_dir).unwrap();
    std::fs::create_dir(&plist_dir).unwrap();
    InstallTarget {
        bin: format!("{bin_dir}/fseventsd-watchdog"),
        helper: format!("{bin_dir}/fseventsd-watchdog-uninstall"),
        plist: format!("{plist_dir}/local.fseventsd-watchdog.plist"),
        bin_dir,
        plist_dir,
        dir,
    }
}

impl InstallTarget {
    /// Runs the preinstall's `main` with `volume`, the fake launchctl
    /// answering `statuses`, and `extra` at the end of the prelude.
    fn preinstall(&self, volume: &str, statuses: &str, extra: &str) -> ShellRun {
        let prelude = format!(
            "readonly BIN_DIR='{}'\nreadonly PLIST_DIR='{}'\nreadonly BIN_DST='{}'\nreadonly HELPER_DST='{}'\nreadonly PLIST_DST='{}'\nreadonly UNLOAD_WAIT_SECONDS=3\nFSW_SCRATCH='{}'\nstatuses=({statuses})\n{extra}",
            self.bin_dir, self.plist_dir, self.bin, self.helper, self.plist, self.dir
        );
        let spec = Harness {
            defs_from: PREINSTALL,
            functions: PREINSTALL_FUNCTIONS,
            from: COMMON,
            extra: &["check_destinations", "main"],
            prelude: &prelude,
        };
        run_functions_env(
            &spec,
            &format!("{LAUNCHCTL_TRAP}\nmain \"${{VOLUME}}\"\necho finished"),
            &[("VOLUME", volume)],
        )
    }
}

impl Drop for InstallTarget {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Scratch stand-ins for the files the postinstall uses.
struct Installing {
    dir: String,
    bin: String,
    plist: String,
    log: String,
    old_dst: String,
    old_tmp: String,
}

fn installing(name: &str) -> Installing {
    let dir = scratch_dir(name);
    let file = |n: &str| format!("{dir}/{n}");
    Installing {
        bin: file("fseventsd-watchdog"),
        plist: file("local.fseventsd-watchdog.plist"),
        log: file("fseventsd-watchdog.log"),
        old_dst: file("old-fseventsd-watchdog"),
        old_tmp: file("old-.fseventsd-watchdog.new"),
        dir,
    }
}

impl Installing {
    /// Runs the postinstall's `main` with `volume` and `extra` at the end
    /// of the prelude.
    fn postinstall(&self, volume: &str, extra: &str) -> ShellRun {
        let prelude = format!(
            "readonly BIN_DST='{}'\nreadonly PLIST_DST='{}'\nreadonly LOG_FILE='{}'\nreadonly OLD_BIN_DST='{}'\nreadonly OLD_BIN_TMP='{}'\nreadonly START_WAIT_SECONDS=3\nFSW_SCRATCH='{}'\n{extra}",
            self.bin, self.plist, self.log, self.old_dst, self.old_tmp, self.dir
        );
        let spec = Harness {
            defs_from: POSTINSTALL,
            functions: POSTINSTALL_FUNCTIONS,
            from: COMMON,
            extra: &["main"],
            prelude: &prelude,
        };
        run_functions_env(
            &spec,
            &format!("{LAUNCHCTL_TRAP}\nmain \"${{VOLUME}}\"\necho not-reached"),
            &[("VOLUME", volume)],
        )
    }

    /// The postinstall's stdout up to the health check, with the start
    /// line found and the check passing.
    fn started(&self) -> String {
        format!(
            "fseventsd-watchdog: Starting the watchdog (launchctl bootstrap system {plist})\n\
             fseventsd-watchdog: Waiting up to 3 s for the watchdog's start line in {log}\n\
             fseventsd-watchdog: check: env {bin} --check\n",
            plist = self.plist,
            log = self.log,
            bin = self.bin
        )
    }
}

impl Drop for Installing {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What `LAUNCHCTL_TRAP` prints when launchctl was never called.
const NO_LAUNCHCTL: &str = "launchctl_log=<>\n";

/// The 0-based index of the one line of `lines` that is exactly `exact`
/// once trimmed.
fn line_index(lines: &[&str], exact: &str) -> usize {
    let found: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].trim() == exact)
        .collect();
    assert_eq!(found.len(), 1, "expected one `{exact}` line");
    found[0]
}

#[test]
fn package_scripts_have_prologue_and_prefix() {
    for template in [PREINSTALL, POSTINSTALL] {
        let (path, assembled) = assembled_from(template, "prologue-install", INSTALL_PKG_LAST);
        for (name, text) in [(template, read(template)), ("assembled", assembled)] {
            let first: Vec<&str> = text.lines().take(6).collect();
            assert_eq!(first, PROLOGUE, "{template} {name}");
        }
        assert_runnable_by_owner(repo_path(template).to_str().unwrap());
        assert_runnable_by_owner(&path);

        // die, step and fail_closed each print one prefixed line, and
        // nothing else in the template prints.
        let text = read(template);
        for name in ["die", "step", "fail_closed"] {
            let body = function_body(&text, name);
            let prints: Vec<&str> = body
                .lines()
                .filter(|l| calls(l, "printf") || calls(l, "echo"))
                .collect();
            assert_eq!(prints.len(), 1, "{template}: {name}");
            assert!(
                prints[0]
                    .trim_start()
                    .starts_with("printf 'fseventsd-watchdog: "),
                "{template}: {name}: {}",
                prints[0]
            );
        }
        let all_prints = text
            .lines()
            .filter(|l| calls(l, "printf") || calls(l, "echo"))
            .count();
        assert_eq!(
            all_prints, 3,
            "{template}: only die, step and fail_closed print"
        );
        assert_eq!(constant(&text, "AS_ROOT"), "", "{template}");
    }
    // common.sh prints nothing itself.
    let common = read(COMMON);
    assert!(
        !common
            .lines()
            .any(|l| calls(l, "printf") || calls(l, "echo")),
        "common.sh prints"
    );
    // The health check's output is prefixed too.
    let main = function_body(&read(POSTINSTALL), "main");
    assert_eq!(main.matches(CHECK_COMMAND).count(), 1, "{main}");
}

#[test]
fn preinstall_rejects_other_volumes_before_any_launchctl_rm_or_pkgutil() {
    // Static: top-level code is only definitions and the last line.
    let (_, text) = assembled_from(PREINSTALL, "pre-top", INSTALL_PKG_LAST);
    let (_, post) = assembled_from(POSTINSTALL, "post-top", INSTALL_PKG_LAST);
    for (name, text) in [("preinstall", &text), ("postinstall", &post)] {
        let top = top_level_lines(text);
        let (final_line, rest) = top.split_last().unwrap();
        assert_eq!(*final_line, INSTALL_PKG_LAST, "{name}");
        for line in rest {
            assert!(
                PROLOGUE[1..].contains(line)
                    || *line == "{"
                    || *line == "}"
                    || is_plain_assignment(line),
                "{name}: top-level `{line}`"
            );
            for arg in ["$1", "$2", "${1", "${2", "$3", "${3", "$@", "$*"] {
                assert!(!line.contains(arg), "{name}: top-level `{line}`");
            }
        }
    }
    // In main, the volume check comes first, before any check or stop.
    let main_body = function_body(&read(PREINSTALL), "main");
    let main: Vec<&str> = main_body.lines().collect();
    assert_eq!(main[0], VOLUME_CHECK);
    let refusal = VOLUME_REFUSAL
        .strip_prefix("fseventsd-watchdog: ")
        .unwrap()
        .trim_end();
    assert_eq!(main[1].trim(), format!("die \"{refusal}\""));
    let check = line_index(&main, "check_destinations");
    let stop = main
        .iter()
        .position(|l| l.trim_start().starts_with("stop_job "))
        .expect("main calls stop_job");
    assert!(0 < check && check < stop);
    // The preinstall never removes, starts or touches the receipt.
    for function in reached_functions(&text, "main") {
        let body = body_of(&text, &function);
        for effect in [
            "/bin/rm",
            "pkgutil",
            "bootstrap",
            "remove_old_location",
            "forget_receipt",
        ] {
            assert!(
                !body.lines().any(|l| code_of(l).contains(effect)),
                "preinstall: {function} uses {effect}"
            );
        }
    }

    // Harness: any other volume stops before anything else runs.
    let target = install_target("pre-volume");
    for volume in ["/Volumes/Backup", "", "//"] {
        let run = target.preinstall(volume, "113", "");
        assert_eq!(run.code, Some(1), "{volume:?}: {run:?}");
        assert_eq!(run.err, VOLUME_REFUSAL, "{volume:?}");
        assert_eq!(run.out, NO_LAUNCHCTL, "{volume:?}");
    }
    // The startup disk goes on (nothing installed, launchd: absent).
    let run = target.preinstall("/", "113", "");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(
        run.out
            .ends_with("finished\nlaunchctl_log=<launchctl print system/test.label\n>\n"),
        "{run:?}"
    );
}

#[test]
fn preinstall_refuses_bad_folders_before_stopping() {
    let target = install_target("pre-folders");
    let bad: [(Option<&str>, Option<&str>); 6] = [
        (Some("501 755 Directory"), None),
        (Some("0 775 Directory"), None),
        (Some("0 757 Directory"), None),
        (Some("0 755 Directory"), Some("0: group:staff allow write")),
        (Some("0 755 Symbolic Link"), None),
        (None, None),
    ];
    for dir in ["/", "/Library", &target.bin_dir, &target.plist_dir] {
        for (stat, acl) in bad {
            let odd = OddDir {
                path: dir,
                stat,
                acl,
            };
            let run = target.preinstall("/", "0", &odd_dir_prelude(Some(&odd)));
            assert_eq!(run.code, Some(1), "{dir} {stat:?} {acl:?}: {run:?}");
            assert!(
                run.err.ends_with(INSTALL_REFUSAL_END),
                "{dir} {stat:?} {acl:?}: {run:?}"
            );
            assert_eq!(run.out, NO_LAUNCHCTL, "{dir} {stat:?}: {run:?}");
        }
    }

    // A missing PrivilegedHelperTools is not checked (the payload
    // creates it), so even an "odd" answer for it does not stop the
    // install.
    std::fs::remove_dir(&target.bin_dir).unwrap();
    let odd = OddDir {
        path: &target.bin_dir,
        stat: Some("501 777 Directory"),
        acl: None,
    };
    let run = target.preinstall("/", "113", &odd_dir_prelude(Some(&odd)));
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(
        !run.err.contains(&format!("stat {}\n", target.bin_dir)),
        "{run:?}"
    );
    std::fs::create_dir(&target.bin_dir).unwrap();

    // A symlink or a folder where a file goes.
    for dest in [&target.bin, &target.helper, &target.plist] {
        for kind in ["symlink", "directory"] {
            if kind == "symlink" {
                std::os::unix::fs::symlink(format!("{}/elsewhere", target.dir), dest).unwrap();
            } else {
                std::fs::create_dir(dest).unwrap();
            }
            let run = target.preinstall("/", "0", "");
            assert_eq!(run.code, Some(1), "{dest} {kind}: {run:?}");
            let messages = messages(&run.err);
            assert_eq!(messages.len(), 1, "{dest} {kind}: {run:?}");
            assert!(
                messages[0].starts_with(&format!("fseventsd-watchdog: {dest} "))
                    && messages[0].ends_with("; remove it yourself and open the installer again"),
                "{dest} {kind}: {run:?}"
            );
            assert_eq!(run.out, NO_LAUNCHCTL, "{dest} {kind}");
            if kind == "symlink" {
                std::fs::remove_file(dest).unwrap();
            } else {
                std::fs::remove_dir(dest).unwrap();
            }
        }
    }

    // Ordinary files there are fine: the install replaces them.
    for dest in [&target.bin, &target.helper, &target.plist] {
        std::fs::write(dest, "x").unwrap();
    }
    let run = target.preinstall("/", "113", "");
    assert_eq!(run.code, Some(0), "{run:?}");
}

#[test]
fn preinstall_fails_closed_on_unclear_launchd() {
    let target = install_target("pre-unclear");
    std::fs::write(&target.plist, "x").unwrap();
    for &status in UNCLEAR_STATUSES {
        let run = target.preinstall("/", &status.to_string(), "");
        assert_eq!(run.code, Some(1), "{status}: {run:?}");
        assert_eq!(
            messages(&run.err).join("\n") + "\n",
            INSTALL_FAIL_CLOSED,
            "{status}"
        );
        assert!(rm_calls(&run.err).is_empty(), "{status}");
    }
    // Loaded, then unclear after the bootout.
    let run = target.preinstall("/", "0 5", "");
    assert_eq!(run.code, Some(1), "{run:?}");
    assert_eq!(messages(&run.err).join("\n") + "\n", INSTALL_FAIL_CLOSED);

    // Still loaded after UNLOAD_WAIT_SECONDS: stopped by plist path (the
    // plist is planned), then by label, then given up on.
    let run = target.preinstall("/", "0", "");
    assert_eq!(run.code, Some(1), "{run:?}");
    assert_eq!(messages(&run.err).join("\n") + "\n", INSTALL_FAIL_CLOSED);
    assert!(rm_calls(&run.err).is_empty());
    assert!(
        run.err
            .contains(&format!("launchctl bootout system {}\n", target.plist)),
        "{run:?}"
    );
    assert!(
        run.err.contains("launchctl bootout system/test.label\n"),
        "{run:?}"
    );

    // A loaded job that goes away: the preinstall succeeds.
    let run = target.preinstall("/", "0 0 113", "");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(run.out.contains("finished\n"), "{run:?}");
}

#[test]
fn postinstall_bootstrap_failure_is_an_error_with_login_items_sentence() {
    let inst = installing("post-bootstrap");
    std::fs::write(&inst.old_dst, "old").unwrap();
    let run = inst.postinstall("/", "BOOTSTRAP_STATUS=5");
    assert_eq!(run.code, Some(1), "{run:?}");
    assert_eq!(messages(&run.err).join("\n") + "\n", BOOTSTRAP_FAILED);
    // remove_old_location was not reached.
    assert!(!run.err.contains("stat "), "{run:?}");
    assert!(!run.out.contains("old copy"), "{run:?}");
    assert!(std::path::Path::new(&inst.old_dst).exists());
    assert!(!run.out.contains("not-reached"));
}

#[test]
fn postinstall_check_failure_is_only_a_warning() {
    let inst = installing("post-warn");
    // Everything fine: no warning, nothing more.
    let run = inst.postinstall("/", "");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(
        run.out,
        format!(
            "{}launchctl_log=<launchctl bootstrap system {}\n>\n",
            inst.started(),
            inst.plist
        )
    );

    // The check fails: a warning, and the old copy is still removed.
    std::fs::write(&inst.old_dst, "old").unwrap();
    let run = inst.postinstall("/", "CHECK_STATUS=1");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(
        run.out.starts_with(&format!(
            "{}{CHECK_WARNING}fseventsd-watchdog: removing the old copy {}\n",
            inst.started(),
            inst.old_dst
        )),
        "{run:?}"
    );
    assert_eq!(rm_calls(&run.err), [inst.old_dst.as_str()]);
    assert!(!std::path::Path::new(&inst.old_dst).exists());
    assert!(!run.out.contains("not-reached"));

    // No start line: a warning, then the check runs anyway.
    let run = inst.postinstall("/", "START_STATUS=1");
    assert_eq!(run.code, Some(0), "{run:?}");
    let warning = format!(
        "fseventsd-watchdog: warning: no start line appeared in {} within 3 s; it may only be slow, so check it in a minute as https://dsifry.github.io/fseventsd-watchdog/#check shows.\n",
        inst.log
    );
    assert!(
        run.out.contains(&format!(
            "{warning}fseventsd-watchdog: check: env {} --check\n",
            inst.bin
        )),
        "{run:?}"
    );
    assert!(!run.out.contains(CHECK_WARNING), "{run:?}");
    assert!(!run.out.contains("not-reached"));

    // Another volume: refused before launchctl.
    for volume in ["/Volumes/Backup", "", "//"] {
        let run = inst.postinstall(volume, "");
        assert_eq!(run.code, Some(1), "{volume:?}: {run:?}");
        assert_eq!(run.err, VOLUME_REFUSAL, "{volume:?}");
        assert_eq!(run.out, NO_LAUNCHCTL, "{volume:?}");
    }
}

#[test]
fn postinstall_runs_check_with_clean_env_and_constant_path() {
    let template = read(POSTINSTALL);
    let main_body = function_body(&template, "main");
    let main: Vec<&str> = main_body.lines().collect();
    assert_eq!(main[0], VOLUME_CHECK);
    let start = line_index(
        &main,
        "start_job_and_wait_for_start_line || die \"macOS did not start the watchdog. If you turned it off in System Settings > General > Login Items & Extensions, turn it on and open this installer again.\"",
    );
    let saw = line_index(&main, "if [ \"${saw_start}\" -eq 0 ]; then");
    let check = line_index(&main, &format!("if ! {CHECK_COMMAND}; then"));
    let old = line_index(&main, "remove_old_location");
    assert_eq!(main.last().unwrap().trim(), "exit 0");
    assert!(0 < start && start < saw && saw < check && check < old);
    assert_eq!(old + 1, main.len() - 1);
    // The postinstall never stops the job or forgets the receipt, and
    // removes only through remove_old_location.
    let (_, text) = assembled_from(POSTINSTALL, "post-effects", INSTALL_PKG_LAST);
    for function in reached_functions(&text, "main") {
        let body = body_of(&text, &function);
        for effect in ["bootout", "pkgutil", "stop_job", "forget_receipt"] {
            assert!(
                !body.lines().any(|l| code_of(l).contains(effect)),
                "postinstall: {function} uses {effect}"
            );
        }
        let rm = body.lines().any(|l| code_of(l).contains("/bin/rm"));
        assert_eq!(rm, function == "remove_old_location", "{function}");
    }
}

/// The one line of `common.sh` with a `${3}`: `stop_job`'s own third
/// argument, not the volume.
const STOP_JOB_THIRD_ARG: &str = "    wait_until_unloaded || die_not_unloaded \"${3}\"";

#[test]
fn root_run_files_use_constant_paths_only() {
    let forms = [
        (
            INSTALL_PKG_LAST,
            assembled_from(PREINSTALL, "const-pre", INSTALL_PKG_LAST).1,
        ),
        (
            INSTALL_PKG_LAST,
            assembled_from(POSTINSTALL, "const-post", INSTALL_PKG_LAST).1,
        ),
        (TERMINAL_LAST, assembled("const-terminal", TERMINAL_LAST).1),
        (PACKAGE_LAST, assembled("const-package", PACKAGE_LAST).1),
    ];
    for (last, text) in &forms {
        for (_, name) in defined_functions(text) {
            for line in body_of(text, &name).lines() {
                let code = code_of(line);
                for needle in ["$0", "BASH_SOURCE", "dirname", "INSTALLER_"] {
                    assert!(!code.contains(needle), "{name}: {line}");
                }
            }
        }
        // The volume ($3) is named only by the last line, which hands it
        // to main. The one other `${3}` is stop_job's own argument.
        let mut third: Vec<&str> = text
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter(|l| l.contains("$3") || l.contains("${3"))
            .collect();
        assert_eq!(third.first(), Some(&STOP_JOB_THIRD_ARG), "{last}");
        third.remove(0);
        let expected: &[&str] = if last.contains("$3") { &[last] } else { &[] };
        assert_eq!(third, expected, "{last}");
        assert_eq!(text.lines().last(), Some(*last));
    }
    // In the install scripts, the volume (main's $1) is only compared.
    for template in [PREINSTALL, POSTINSTALL] {
        let main = function_body(&read(template), "main");
        let uses: Vec<&str> = main
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter(|l| {
                l.contains("${1") || l.contains("$1") || l.contains("$@") || l.contains("$*")
            })
            .collect();
        assert_eq!(uses, [VOLUME_CHECK], "{template}");
    }
}

#[test]
fn package_scripts_pass_shellcheck() {
    let (pre, _) = assembled_from(PREINSTALL, "shellcheck-pre", INSTALL_PKG_LAST);
    let (post, _) = assembled_from(POSTINSTALL, "shellcheck-post", INSTALL_PKG_LAST);
    support::shellcheck(&[PREINSTALL, POSTINSTALL, &pre]);
    shellcheck_postinstall(&post);
}

/// The common.sh functions that only `stop_job` reaches. The
/// postinstall never stops the job, so shellcheck notes them as never
/// invoked there (SC2329, info); common.sh may not mark them, because
/// other functions call them (`common_shellcheck_directives_are_pinned`).
const ONLY_STOP_JOB_REACHES: &[&str] = &[
    "query_job",
    "job_loaded_or_die",
    "wait_until_unloaded",
    "die_not_unloaded",
    "planned",
];

/// Runs shellcheck on the assembled postinstall with the usual options,
/// and passes it only if every finding is SC2329 on the definition of a
/// function in `ONLY_STOP_JOB_REACHES`, and each of those is noted (so a
/// change that makes them reachable shows up here). Skips like
/// `support::shellcheck`, which the caller has run first.
fn shellcheck_postinstall(path: &str) {
    if Command::new("shellcheck")
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }
    let out = Command::new("shellcheck")
        .args(["--shell=bash", "--severity=style", "-x", "--format=gcc"])
        .arg(path)
        .current_dir(repo_path(""))
        .output()
        .expect("run shellcheck");
    let report = String::from_utf8_lossy(&out.stdout).into_owned();
    let text = std::fs::read_to_string(path).unwrap();
    let defined = defined_functions(&text);
    let mut noted: Vec<String> = Vec::new();
    for finding in report.lines() {
        let rest = finding
            .strip_prefix(&format!("{path}:"))
            .unwrap_or_else(|| panic!("{finding}"));
        let (line, rest) = rest.split_once(':').unwrap();
        let line: usize = line.parse().unwrap();
        assert!(
            rest.starts_with("1: note: ") && rest.ends_with("[SC2329]"),
            "{finding}"
        );
        let name = defined
            .iter()
            .find(|(at, _)| *at == line)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| panic!("{finding}"));
        assert!(ONLY_STOP_JOB_REACHES.contains(&name.as_str()), "{finding}");
        noted.push(name);
    }
    noted.sort_unstable();
    let mut expected = ONLY_STOP_JOB_REACHES.to_vec();
    expected.sort_unstable();
    assert_eq!(noted, expected, "{report}");
    // They really are unreachable from main.
    let reached = reached_functions(&text, "main");
    for name in ONLY_STOP_JOB_REACHES {
        assert!(!reached.contains(&name.to_string()), "{name}");
    }
}
