//! Helpers shared by the integration tests that read and run the shell
//! scripts: line finders, the quote-aware `code_of`, shellcheck, and the
//! function harness.
//!
//! The harness never runs a script as a whole. It copies named shell
//! functions out of a file, replaces every system tool they call with a
//! fake, and refuses to run if a copied line would still run a real
//! program (S4). Every run first checks that the tests are not root (S3).

#![allow(dead_code)]

use std::path::PathBuf;
use std::process::Command;

/// System tools the scripts may only call by absolute path.
pub const SYSTEM_TOOLS: &[&str] = &[
    "sudo",
    "launchctl",
    "install",
    "mv",
    "rm",
    "cp",
    "chown",
    "chmod",
    "mkdir",
    "rmdir",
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

pub fn repo_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative)
}

pub fn read(relative: &str) -> String {
    let path = repo_path(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Stops the test if it runs as root: nothing here may run shell code
/// as root (S3).
pub fn assert_not_root() {
    // SAFETY: geteuid takes no arguments and cannot fail.
    let euid = unsafe { libc::geteuid() };
    assert_ne!(euid, 0, "these tests must not run as root");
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
pub fn code_of(line: &str) -> String {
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

/// The function names a file defines, with the 1-based line of each
/// `name() {`, in order.
pub fn defined_functions(script: &str) -> Vec<(usize, String)> {
    script
        .lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let name = line.strip_suffix("() {")?;
            let plain = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            plain.then(|| (i + 1, name.to_owned()))
        })
        .collect()
}

/// True if a code line of `body` calls `name` (a whole word outside
/// quotes).
pub fn calls(body: &str, name: &str) -> bool {
    body.lines().any(|line| {
        code_of(line)
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|word| word == name)
    })
}

/// The 1-based numbers of the lines whose code (see `code_of`) contains
/// `needle`.
pub fn code_lines_with(script: &str, needle: &str) -> Vec<usize> {
    script
        .lines()
        .enumerate()
        .filter(|(_, line)| code_of(line).contains(needle))
        .map(|(i, _)| i + 1)
        .collect()
}

/// The 1-based numbers of the lines that contain `needle` anywhere
/// (quoted or not), comments excluded.
pub fn lines_with(script: &str, needle: &str) -> Vec<usize> {
    script
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with('#') && line.contains(needle))
        .map(|(i, _)| i + 1)
        .collect()
}

/// The single line number where `needle` appears, or a panic that names
/// the needle.
pub fn only_line(script: &str, needle: &str) -> usize {
    let found = lines_with(script, needle);
    assert_eq!(found.len(), 1, "expected exactly one line with `{needle}`");
    found[0]
}

/// The value of a `readonly NAME="value"` line.
pub fn constant(script: &str, name: &str) -> String {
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

/// The body of the shell function `name`: the lines after `name() {`
/// up to the closing `}` in the first column.
pub fn function_body(script: &str, name: &str) -> String {
    let start = only_line(script, &format!("{name}() {{"));
    script
        .lines()
        .skip(start)
        .take_while(|line| *line != "}")
        .collect::<Vec<_>>()
        .join("\n")
}

/// The shell function `name` as the file has it, whole: from the line
/// that is exactly `name() {` to the closing `}` in the first column.
pub fn function_text(script: &str, name: &str) -> String {
    let opening = format!("{name}() {{");
    let starts: Vec<usize> = script
        .lines()
        .enumerate()
        .filter(|(_, line)| *line == opening)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(starts.len(), 1, "expected exactly one `{opening}` line");
    let body: Vec<&str> = script
        .lines()
        .skip(starts[0] + 1)
        .take_while(|line| *line != "}")
        .collect();
    format!("{opening}\n{}\n}}\n", body.join("\n"))
}

/// Runs shellcheck on each file (paths relative to the repository
/// root, which is also its working directory, so `-x` finds sourced
/// files). Skips when shellcheck is not installed, unless
/// `FSW_REQUIRE_SHELLCHECK=1`, in which case that is a failure.
pub fn shellcheck(files: &[&str]) {
    let required = std::env::var("FSW_REQUIRE_SHELLCHECK").is_ok_and(|v| v == "1");
    if Command::new("shellcheck")
        .arg("--version")
        .output()
        .is_err()
    {
        assert!(
            !required,
            "shellcheck is not installed, and FSW_REQUIRE_SHELLCHECK=1"
        );
        eprintln!("shellcheck is not installed; skipping (it is optional)");
        return;
    }
    for file in files {
        let out = Command::new("shellcheck")
            .args(["--shell=bash", "--severity=style", "-x"])
            .arg(file)
            .current_dir(repo_path(""))
            .output()
            .expect("run shellcheck");
        assert!(
            out.status.success(),
            "{file}:\n{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

/// What a harness shell did.
#[derive(Debug)]
pub struct ShellRun {
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

/// One folder the fake `stat`/`ls` describe as something other than a
/// plain root-only directory.
pub struct OddDir<'a> {
    pub path: &'a str,
    /// What `stat -f '%u %Lp %HT'` prints; `None`: `stat` fails.
    pub stat: Option<&'a str>,
    /// The extra `ls -lde` line (an ACL entry), if any.
    pub acl: Option<&'a str>,
}

/// Prelude lines that make the fake `stat`/`ls` describe `odd` (every
/// other folder is `0 755 Directory` with no ACL).
pub fn odd_dir_prelude(odd: Option<&OddDir<'_>>) -> String {
    let Some(dir) = odd else {
        return String::new();
    };
    for text in [Some(dir.path), dir.stat, dir.acl].into_iter().flatten() {
        assert!(!text.contains('\''), "put in single quotes: {text}");
    }
    format!(
        "ODD_PATH='{}'\nODD_STAT='{}'\nODD_ACL='{}'\n",
        dir.path,
        dir.stat.unwrap_or(""),
        dir.acl.unwrap_or("")
    )
}

/// What a harness run copies, and from where.
pub struct Harness<'a> {
    /// The file supplying `die`, `step`, `fail_closed`, `REFUSAL` and
    /// `AGAIN` (the script under test).
    pub defs_from: &'a str,
    /// The functions to copy from `from`, in order.
    pub functions: &'a [&'a str],
    /// The file supplying `functions` (normally `pkg/lib/common.sh`),
    /// and the globals and `LAUNCHCTL_NO_SUCH_JOB`.
    pub from: &'a str,
    /// More functions, copied from `defs_from` after `functions` (for
    /// example the installer's `on_exit`).
    pub extra: &'a [&'a str],
    /// Constants, `AS_ROOT` and fake statuses. Not copied code, so the
    /// guard does not apply to it.
    pub prelude: &'a str,
}

/// Each system tool the copied code may name, and its fake. The `env`
/// literal comes first and is the one substitution whose text has an
/// unquoted `/`: only this exact literal is replaced.
const SUBSTITUTIONS: &[(&str, &str)] = &[
    (
        "/usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin",
        "fake_env",
    ),
    ("/bin/launchctl", "fake_launchctl"),
    ("/bin/sleep", "fake_sleep"),
    ("/usr/bin/stat", "fake_stat"),
    ("/bin/ls", "fake_ls"),
    ("/bin/rm", "fake_rm"),
    ("/bin/mv", "fake_mv"),
    ("/usr/bin/install", "fake_install"),
    ("/usr/bin/awk", "fake_awk"),
    ("/usr/sbin/pkgutil", "fake_pkgutil"),
];

/// True if the guard refuses `line`: once quoted text is dropped, it
/// still has a `/` (a path to a real program) or `sudo`.
pub fn guard_refuses(line: &str) -> bool {
    let code = code_of(line).replace(">/dev/null", "");
    code.contains('/') || code.contains("sudo")
}

/// `copied` with every system tool replaced by its fake, or the first
/// line the guard refuses.
pub fn harness_code(copied: &str) -> Result<String, String> {
    let mut code = copied.to_owned();
    for (real, fake) in SUBSTITUTIONS {
        code = code.replace(real, fake);
    }
    match code.lines().find(|line| guard_refuses(line)) {
        Some(line) => Err(line.to_owned()),
        None => Ok(code),
    }
}

/// The top-level globals of `common.sh` that the harness copies.
const GLOBALS: &[&str] = &[
    "job_state=\"unknown\"",
    "launchctl_status=0",
    "planned_files=\":\"",
    "stopped=0",
    "saw_start=0",
    "old_removed=0",
    "receipt_forgotten=0",
];

/// The fakes. Each one only accepts the calls the copied functions make
/// and exits 97 on anything else.
const FAKES: &str = r#"fake_launchctl() {
  case "${1:-}" in
    print)
      if [ "$#" -ne 2 ] || [ "${2}" != "system/${LABEL}" ]; then
        exit 97
      fi
      ;;
    bootout | bootstrap) ;;
    *) exit 97 ;;
  esac
  printf 'launchctl %s\n' "$*" >&2
  launchctl_log="${launchctl_log}launchctl $*
"
  case "${1}" in
    bootout) return 0 ;;
    bootstrap) return "${BOOTSTRAP_STATUS:-0}" ;;
  esac
  local i="${calls}"
  calls="$((calls + 1))"
  if [ "${i}" -ge "${#statuses[@]}" ]; then
    i="$((${#statuses[@]} - 1))"
  fi
  return "${statuses[${i}]}"
}
fake_sleep() {
  sleeps="$((sleeps + 1))"
}
fake_stat() {
  if [ "$#" -ne 3 ] || [ "${1}" != "-f" ] || [ "${2}" != "%u %Lp %HT" ]; then
    exit 97
  fi
  printf 'stat %s\n' "${3}" >&2
  if [ -n "${ODD_PATH}" ] && [ "${3}" = "${ODD_PATH}" ]; then
    if [ -z "${ODD_STAT}" ]; then
      return 1
    fi
    printf '%s\n' "${ODD_STAT}"
    return 0
  fi
  printf '0 755 Directory\n'
}
fake_ls() {
  if [ "$#" -ne 2 ] || [ "${1}" != "-lde" ]; then
    exit 97
  fi
  printf 'drwxr-xr-x  6 root  wheel  192 Dec  5 07:14 %s\n' "${2}"
  if [ -n "${ODD_PATH}" ] && [ "${2}" = "${ODD_PATH}" ]; then
    printf '%s\n' "${ODD_ACL}"
  fi
}
fake_sudo() {
  printf 'sudo %s\n' "$*" >&2
  "$@"
}
fake_rm() {
  printf 'rm %s\n' "$*" >&2
  local arg
  for arg in "$@"; do
    case "${arg}" in
      -f) continue ;;
      -*) exit 97 ;;
      */../* | */..) exit 97 ;;
    esac
    if [ -z "${FSW_SCRATCH}" ]; then
      exit 97
    fi
    case "${arg}" in
      "${FSW_SCRATCH}"/*) ;;
      *) exit 97 ;;
    esac
  done
  for arg in "$@"; do
    if [ "${arg}" = "-f" ] || [ "${arg}" = "${RM_LEAVE}" ]; then
      continue
    fi
    /bin/rm -f -- "${arg}"
  done
}
fake_mv() {
  printf 'mv %s\n' "$*" >&2
}
fake_install() {
  printf 'install %s\n' "$*" >&2
}
fake_awk() {
  case "${1:-}" in
    'END { print NR }') printf '%s\n' "${LOG_LINES}" ;;
    -v)
      awk_probes=$((awk_probes + 1))
      if [ "${START_FOUND_AT}" -gt 0 ] && [ "${awk_probes}" -ge "${START_FOUND_AT}" ]; then
        return 0
      fi
      return "${START_STATUS}"
      ;;
    '{ print "fseventsd-watchdog: check: " $0 }')
      local line
      while IFS= read -r line; do
        printf 'fseventsd-watchdog: check: %s\n' "${line}"
      done
      ;;
    *) exit 97 ;;
  esac
}
fake_pkgutil() {
  printf 'pkgutil %s\n' "$*" >&3
  if [ "$#" -ne 2 ] || [ "${2}" != "${PKG_ID}" ]; then
    exit 97
  fi
  case "${1}" in
    --pkg-info) return "${PKGINFO_STATUS}" ;;
    --forget)
      if [ -n "${FORGET_OUTPUT}" ]; then
        printf '%s\n' "${FORGET_OUTPUT}"
      fi
      return "${FORGET_STATUS}"
      ;;
  esac
  exit 97
}
fake_env() {
  printf 'env %s\n' "$*" >&2
  return "${CHECK_STATUS}"
}
"#;

/// Runs `tail` in a fresh bash (empty environment) that has the
/// definitions from `spec.defs_from`, the globals and `spec.functions`
/// from `spec.from`, and `spec.extra` from `spec.defs_from`, with every
/// system tool replaced by a fake.
///
/// The fakes: `fake_launchctl` answers `print` from the `statuses`
/// queue (the last one repeats; `calls` counts them), returns 0 for
/// `bootout` and `BOOTSTRAP_STATUS` (default 0) for `bootstrap`, and
/// records each call on stderr and in `launchctl_log` as
/// `launchctl <args>` (the log matters for `print`, whose stderr
/// `query_job` discards). `fake_sleep` counts in `sleeps`. `fake_stat`
/// and `fake_ls` describe every folder as a root-only directory except
/// `ODD_PATH` (see `odd_dir_prelude`). `fake_rm` really removes, but only
/// paths under `FSW_SCRATCH` (and not `RM_LEAVE`); any other path exits
/// 97. `fake_sudo` records and runs its arguments (`AS_ROOT=fake_sudo`
/// for the source-script form). `fake_awk` prints `LOG_LINES` for the
/// line count and returns `START_STATUS` for the start-line search, except that from
/// probe number `START_FOUND_AT` (when above 0) on it returns 0. For the
/// postinstall's health-check program it prefixes each line it reads,
/// as the real one does.
/// `fake_pkgutil` accepts only `--pkg-info`/`--forget` of `PKG_ID`: it
/// returns `PKGINFO_STATUS` (default 1: no receipt) for `--pkg-info`,
/// and prints `FORGET_OUTPUT` (if set) and returns `FORGET_STATUS` for
/// `--forget`. It records each call as `pkgutil <args>` on fd 3, the
/// harness's stderr, so the record survives the callers' redirections
/// and stays out of captured output. `fake_env` records and returns
/// `CHECK_STATUS`.
///
/// Panics instead of running if a copied line would run anything but
/// shell builtins, the fakes and the copied functions.
pub fn run_functions(spec: &Harness<'_>, tail: &str) -> ShellRun {
    run_functions_env(spec, tail, &[])
}

/// `run_functions` with `env` set in bash's (otherwise empty)
/// environment. Pass paths and other data this way, and have the
/// prelude or tail read them as `"${NAME}"`: the value is then never
/// part of the script text, so a `$` or a quote in it is not expanded.
pub fn run_functions_env(spec: &Harness<'_>, tail: &str, env: &[(&str, &str)]) -> ShellRun {
    assert_not_root();
    let defs = read(spec.defs_from);
    let from = read(spec.from);
    let mut copied = String::new();
    for exact in GLOBALS {
        let found = from.lines().filter(|line| line == exact).count();
        assert_eq!(found, 1, "{}: one top-level `{exact}` line", spec.from);
        copied += &format!("{exact}\n");
    }
    let no_such_job = only_line(&from, "readonly LAUNCHCTL_NO_SUCH_JOB=");
    copied += from.lines().nth(no_such_job - 1).unwrap();
    copied += "\n";
    let line = only_line(&defs, "readonly REFUSAL=");
    copied += defs.lines().nth(line - 1).unwrap();
    copied += "\n";
    // AGAIN is readonly except in the uninstall helper, where choose_mode
    // changes it; either way there is one top-level line.
    let again: Vec<&str> = defs
        .lines()
        .filter(|line| line.starts_with("readonly AGAIN=") || line.starts_with("AGAIN="))
        .collect();
    assert_eq!(
        again.len(),
        1,
        "{}: one top-level AGAIN line",
        spec.defs_from
    );
    copied += again[0];
    copied += "\n";
    for name in ["die", "step", "fail_closed"] {
        copied += &function_text(&defs, name);
    }
    for name in spec.functions {
        copied += &function_text(&from, name);
    }
    for name in spec.extra {
        copied += &function_text(&defs, name);
    }
    let copied = harness_code(&copied)
        .unwrap_or_else(|line| panic!("{}: refusing to run `{line}`", spec.from));

    let program = format!(
        r#"set -euo pipefail
exec 3>&2
statuses=(113)
calls=0
sleeps=0
launchctl_log=""
LABEL="test.label"
AS_ROOT=""
ODD_PATH=""
ODD_STAT=""
ODD_ACL=""
FSW_SCRATCH=""
RM_LEAVE=""
LOG_LINES=0
START_STATUS=0
START_FOUND_AT=0
awk_probes=0
PKG_ID="test.pkg.id"
PKGINFO_STATUS=1
FORGET_STATUS=0
FORGET_OUTPUT=""
CHECK_STATUS=0
{prelude}
{FAKES}
{copied}
{tail}
"#,
        prelude = spec.prelude,
    );
    let out = Command::new("/bin/bash")
        .arg("-c")
        .arg(&program)
        .env_clear()
        .envs(env.iter().copied())
        .output()
        .expect("run bash");
    ShellRun {
        code: out.status.code(),
        out: String::from_utf8_lossy(&out.stdout).into_owned(),
        err: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}
