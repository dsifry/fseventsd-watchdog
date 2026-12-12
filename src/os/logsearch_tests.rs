use super::*;
use crate::config::PRODUCTION;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The record from the live incident of 2026-12-11 (spec F9).
const INCIDENT: &str = "2026-12-11 14:23:50.325 E  fseventsd[56148:f13bc0b] [com.apple.fsevents:daemon] event table has grown too large. (filled 196608 / mask 0x3ffff)";

const HEADER: &str = "Timestamp               Ty Process[PID:TID]";

const T: i64 = 1_796_999_030_325_000;

#[test]
fn parses_incident_line() {
    let out = format!("Filtering the log data using \"x\"\n{HEADER}\n{INCIDENT}\n");
    assert_eq!(
        parse_records(&out, "fseventsd"),
        vec![Match {
            pid: 56148,
            at: UtcMicros(T),
        }]
    );
}

#[test]
fn ignores_header_and_filtering_lines() {
    let out = format!("Filtering the log data using \"x\"\n{HEADER}\n\n");
    assert!(parse_records(&out, "fseventsd").is_empty());
}

#[test]
fn pid_comes_from_header_not_message() {
    let out = "2026-12-11 14:23:50.325 E  logger[7:1f] text fseventsd[1234:5] more\n\
               fseventsd[99:1] continuation line\n";
    assert!(parse_records(out, "fseventsd").is_empty());
    assert_eq!(parse_records(out, "logger").len(), 1);
    assert_eq!(parse_records(out, "logger")[0].pid, 7);
}

#[test]
fn activity_record_with_library_parens() {
    let out = "2026-12-11 14:23:50.325 Df fseventsd[321:abc] (libsystem.dylib) event table\n";
    assert_eq!(
        parse_records(out, "fseventsd"),
        vec![Match {
            pid: 321,
            at: UtcMicros(T),
        }]
    );
}

#[test]
fn record_ending_at_bracket_parses() {
    let out = "2026-12-11 14:23:50.325 E  fseventsd[321:abc]\n";
    assert_eq!(parse_records(out, "fseventsd").len(), 1);
}

#[test]
fn record_with_empty_thread_id_parses() {
    // Real `log show` output has records like `callservicesd[13184:]`.
    let out = "2026-12-11 14:23:50.325 UA fseventsd[321:] (lib) m\n";
    assert_eq!(
        parse_records(out, "fseventsd"),
        vec![Match {
            pid: 321,
            at: UtcMicros(T),
        }]
    );
}

#[test]
fn wrong_image_ignored() {
    let out = "2026-12-11 14:23:50.325 E  notfseventsd[5:6] x\n\
               2026-12-11 14:23:50.325 E  fseventsd2[5:6] x\n";
    assert!(parse_records(out, "fseventsd").is_empty());
}

#[test]
fn header_allows_spaces_in_name() {
    let line = "2026-12-11 14:23:50.325 Df iStat Menus Menubar[3421:470d] hello";
    assert!(is_record_header(line));
    assert!(parse_records(line, "fseventsd").is_empty());
    assert_eq!(parse_records(line, "iStat Menus Menubar").len(), 1);
}

#[test]
fn header_rejections() {
    let good = "2026-12-11 14:23:50.325 E  fseventsd[1:a] m";
    assert!(is_record_header(good));
    for bad in [
        "",
        "short",
        "é2026-12-11 14:23:50.32",
        "2026-13-11 14:23:50.325 E  fseventsd[1:a] m",
        "2026-12-11 14:23:50.325",
        "2026-12-11 14:23:50.325E  fseventsd[1:a] m",
        "2026-12-11 14:23:50.325 E",
        "2026-12-11 14:23:50.325  E fseventsd[1:a] m",
        "2026-12-11 14:23:50.325 Err fseventsd[1:a] m",
        "2026-12-11 14:23:50.325 E  [1:a] m",
        "2026-12-11 14:23:50.325 E  fseventsd m",
        "2026-12-11 14:23:50.325 E  fseventsd[1:a",
        "2026-12-11 14:23:50.325 E  fseventsd[1:a]x",
        "2026-12-11 14:23:50.325 E  fseventsd[1a] m",
        "2026-12-11 14:23:50.325 E  fseventsd[:a] m",
        "2026-12-11 14:23:50.325 E  fseventsd[+1:a] m",
        "2026-12-11 14:23:50.325 E  fseventsd[99999999999:a] m",
        "2026-12-11 14:23:50.325 E  fseventsd[1:xyz] m",
    ] {
        assert!(!is_record_header(bad), "should reject {bad:?}");
    }
}

#[test]
fn first_valid_bracket_is_the_header() {
    // An earlier `[` that is not a header token is skipped.
    assert!(is_record_header(
        "2026-12-11 14:23:50.325 E  a [b] c[1:a] m"
    ));
}

#[test]
fn build_args_since_has_offset() {
    let args = build_args(&Window::Since(UtcMicros(T)), "P");
    assert_eq!(
        args,
        [
            "show",
            "--style",
            "compact",
            "--timezone",
            "UTC",
            "--start",
            "2026-12-11 14:23:50+0000",
            "--predicate",
            "P"
        ]
    );
}

#[test]
fn build_args_last() {
    let args = build_args(&Window::Last(Duration::from_secs(600)), "P");
    assert_eq!(
        args,
        [
            "show",
            "--style",
            "compact",
            "--timezone",
            "UTC",
            "--last",
            "600s",
            "--predicate",
            "P"
        ]
    );
}

#[test]
fn poll_since_table() {
    let now = UtcMicros(1_000_000_000_000);
    let secs = |s: i64| UtcMicros(now.0 - s * 1_000_000);
    let old_start = secs(100_000);
    // No last success: now - 300 s.
    assert_eq!(poll_since(now, None, old_start), secs(300));
    // Last success 10 min ago: that minus 60 s.
    assert_eq!(poll_since(now, Some(secs(600)), old_start), secs(660));
    // Recent success: capped at now - 300 s.
    assert_eq!(poll_since(now, Some(secs(30)), old_start), secs(300));
    // Target started later than both: its start.
    assert_eq!(poll_since(now, None, secs(100)), secs(100));
    assert_eq!(poll_since(now, Some(secs(600)), secs(100)), secs(100));
}

/// A fake `log` in a fresh directory, leaked to `&'static str`.
fn fake_log(body: &str) -> &'static str {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("fswd-logsearch-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("log");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    Box::leak(path.to_str().unwrap().to_owned().into_boxed_str())
}

const LONG: Duration = Duration::from_secs(10);

fn search_with(cfg: &Config, stop: Option<&AtomicBool>) -> Result<SearchResult, OsError> {
    RealLogSearch {
        cfg,
        predicate: "PRED",
        image: "fseventsd",
    }
    .search(Window::Last(Duration::from_secs(120)), LONG, stop)
}

#[test]
fn real_logsearch_returns_matches_argv_and_output() {
    let fake = fake_log(&format!("echo '{INCIDENT}'"));
    let cfg = Config {
        log: fake,
        ..PRODUCTION
    };
    let result = search_with(&cfg, None).unwrap();
    assert_eq!(
        result.matches,
        vec![Match {
            pid: 56148,
            at: UtcMicros(T),
        }]
    );
    assert_eq!(result.argv.last().map(String::as_str), Some("PRED"));
    assert!(result.argv.contains(&"120s".to_owned()));
    assert!(result.output.contains("event table has grown"));
}

#[test]
fn real_logsearch_passes_argv_to_child() {
    let fake =
        fake_log("[ \"$1\" = show ] && [ \"$8\" = --predicate ] && [ \"$9\" = PRED ] || exit 9");
    let cfg = Config {
        log: fake,
        ..PRODUCTION
    };
    assert!(search_with(&cfg, None).unwrap().matches.is_empty());
}

#[test]
fn real_logsearch_nonzero_exit_is_error() {
    let fake = fake_log("echo out; echo '  boom  ' >&2; exit 5");
    let cfg = Config {
        log: fake,
        ..PRODUCTION
    };
    assert_eq!(
        search_with(&cfg, None).unwrap_err(),
        OsError::Exit {
            cmd: "log",
            code: 5,
            stderr: "boom".to_owned(),
        }
    );
}

#[test]
fn real_logsearch_spawn_error() {
    let cfg = Config {
        log: "/nonexistent/fswd-log",
        ..PRODUCTION
    };
    assert_eq!(
        search_with(&cfg, None).unwrap_err(),
        OsError::Spawn {
            cmd: "/nonexistent/fswd-log",
            errno: libc::ENOENT,
        }
    );
}

#[test]
fn real_logsearch_honours_stop_flag() {
    let fake = fake_log("sleep 30");
    let cfg = Config {
        log: fake,
        ..PRODUCTION
    };
    let stop = AtomicBool::new(true);
    assert_eq!(
        search_with(&cfg, Some(&stop)).unwrap_err(),
        OsError::Timeout { cmd: fake }
    );
}

#[test]
fn real_logsearch_deadline_is_timeout() {
    let fake = fake_log("sleep 30");
    let cfg = Config {
        log: fake,
        ..PRODUCTION
    };
    let err = RealLogSearch {
        cfg: &cfg,
        predicate: "PRED",
        image: "fseventsd",
    }
    .search(
        Window::Last(Duration::from_secs(1)),
        Duration::from_millis(200),
        None,
    )
    .unwrap_err();
    assert_eq!(err, OsError::Timeout { cmd: fake });
}

#[test]
fn real_logsearch_output_cap_is_error() {
    let fake = fake_log("yes | head -c 5000");
    let cfg = Config {
        log: fake,
        output_cap: 100,
        ..PRODUCTION
    };
    assert_eq!(
        search_with(&cfg, None).unwrap_err(),
        OsError::OutputCapped { cmd: fake }
    );
}
