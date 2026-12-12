use super::*;
use std::io;

/// A writer whose every write fails.
struct FailingWriter;

impl io::Write for FailingWriter {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("disk full"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("disk full"))
    }
}

/// 2026-12-09T17:30:02Z
fn t() -> UtcMicros {
    UtcMicros(1_796_837_402_000_000)
}

fn parse_value(value: &str) -> String {
    let line = LogLine::new(t(), Level::Info, Event::Skip).kv("k", value);
    let parsed = parse_line(&line.render()).expect("rendered line parses");
    assert_eq!(parsed.fields.len(), 1);
    parsed.fields[0].1.clone()
}

#[test]
fn renders_spec_example() {
    let line = LogLine::new(t(), Level::Info, Event::Restart)
        .kv("reason", "warning")
        .kv("pid", 56148);
    assert_eq!(
        line.render(),
        "2026-12-09T17:30:02Z INFO restart reason=warning pid=56148"
    );
}

#[test]
fn renders_every_level_and_event_and_parses_them_back() {
    let levels = [Level::Info, Level::Warn, Level::Error];
    let events = [
        Event::Start,
        Event::Status,
        Event::Restart,
        Event::Restarted,
        Event::Skip,
        Event::Deferred,
        Event::Rate,
        Event::Error,
        Event::Stop,
    ];
    for level in levels {
        for event in events {
            let rendered = LogLine::new(t(), level, event).render();
            let parsed = parse_line(&rendered).expect("parses");
            assert_eq!(parsed.at, t());
            assert_eq!(parsed.level, level);
            assert_eq!(parsed.event, event);
            assert!(parsed.fields.is_empty());
        }
    }
    assert_eq!(
        LogLine::new(t(), Level::Warn, Event::Restarted).render(),
        "2026-12-09T17:30:02Z WARN restarted"
    );
    assert_eq!(
        LogLine::new(t(), Level::Error, Event::Deferred).render(),
        "2026-12-09T17:30:02Z ERROR deferred"
    );
    assert!(
        LogLine::new(t(), Level::Info, Event::Status)
            .render()
            .contains("INFO status")
    );
    assert!(
        LogLine::new(t(), Level::Info, Event::Rate)
            .render()
            .ends_with("INFO rate")
    );
    assert!(
        LogLine::new(t(), Level::Info, Event::Error)
            .render()
            .ends_with("INFO error")
    );
    assert!(
        LogLine::new(t(), Level::Info, Event::Stop)
            .render()
            .ends_with("INFO stop")
    );
    assert!(
        LogLine::new(t(), Level::Info, Event::Skip)
            .render()
            .ends_with("INFO skip")
    );
    assert!(
        LogLine::new(t(), Level::Info, Event::Start)
            .render()
            .ends_with("INFO start")
    );
}

#[test]
fn quotes_and_escapes() {
    let line = LogLine::new(t(), Level::Info, Event::Skip).kv("m", "a \"b\"\nc");
    let rendered = line.render();
    assert!(rendered.ends_with(r#"m="a \"b\"\nc""#), "{rendered}");
    assert!(!rendered.contains('\n'));

    let cases = [
        ("", r#"k="""#),
        ("plain", "k=plain"),
        ("a b", r#"k="a b""#),
        ("a=b", r#"k="a=b""#),
        ("a\\b", r#"k="a\\b""#),
        ("a\rb", r#"k="a\rb""#),
        ("a\tb", r#"k="a\tb""#),
        ("a\u{1}b", r#"k="a\x01b""#),
        ("a\u{7f}b", r#"k="a\x7fb""#),
        ("caf\u{e9}", "k=caf\u{e9}"),
    ];
    for (value, expected) in cases {
        let rendered = LogLine::new(t(), Level::Info, Event::Skip)
            .kv("k", value)
            .render();
        assert!(rendered.ends_with(expected), "{rendered} vs {expected}");
    }
}

#[test]
fn hint_adds_field_only_when_some() {
    let without = LogLine::new(t(), Level::Error, Event::Error).hint(None);
    assert_eq!(without.render(), "2026-12-09T17:30:02Z ERROR error");
    let with = LogLine::new(t(), Level::Error, Event::Error).hint(Some("run as root"));
    assert_eq!(
        with.render(),
        r#"2026-12-09T17:30:02Z ERROR error hint="run as root""#
    );
}

#[test]
fn escape_round_trips_through_parse_line() {
    for value in [
        "a b",
        "say \"hi\"",
        "back\\slash",
        "line1\nline2",
        "ctl\u{1}x",
        "a=b",
        "",
        "plain",
        "tab\tcr\r",
        "del\u{7f}",
        "caf\u{e9} \u{1f600}",
    ] {
        assert_eq!(parse_value(value), value);
    }
}

#[test]
fn multiple_fields_round_trip_in_order() {
    let line = LogLine::new(t(), Level::Warn, Event::Rate)
        .kv("count", 5)
        .kv("msg", "too many restarts")
        .kv("last", "x");
    let parsed = parse_line(&line.render()).unwrap();
    assert_eq!(
        parsed.fields,
        vec![
            ("count".to_string(), "5".to_string()),
            ("msg".to_string(), "too many restarts".to_string()),
            ("last".to_string(), "x".to_string()),
        ]
    );
}

#[test]
fn forged_restart_line_in_value_stays_one_line() {
    let forged = "x\n2026-12-09T17:30:02Z INFO restart reason=forged pid=1";
    let rendered = LogLine::new(t(), Level::Error, Event::Error)
        .kv("detail", forged)
        .render();
    assert_eq!(rendered.lines().count(), 1);
    let parsed = parse_line(&rendered).unwrap();
    assert_eq!(parsed.event, Event::Error);
    assert_eq!(parsed.fields.len(), 1);
    assert_eq!(parsed.fields[0].1, forged);
}

#[test]
fn parse_line_rejects_garbage() {
    let bad = [
        "",
        "garbage",
        "2026-12-09T17:30:02Z",
        "2026-12-09T17:30:02Z INFO",
        "yesterday INFO start",
        "2026-12-09T17:30:02Z LOUD start",
        "2026-12-09T17:30:02Z INFO explode",
        "2026-12-09T17:30:02Z INFO start novalue",
        "2026-12-09T17:30:02Z INFO start =v",
        "2026-12-09T17:30:02Z INFO start k=\"unterminated",
        "2026-12-09T17:30:02Z INFO start k=\"a\"junk",
        r#"2026-12-09T17:30:02Z INFO start k="bad\q""#,
        r#"2026-12-09T17:30:02Z INFO start k="bad\x""#,
        r#"2026-12-09T17:30:02Z INFO start k="bad\xZZ""#,
        r#"2026-12-09T17:30:02Z INFO start k="bad\x+1""#,
        r#"2026-12-09T17:30:02Z INFO start k="bad\"#,
    ];
    for line in bad {
        assert!(parse_line(line).is_none(), "should reject {line:?}");
    }
}

#[test]
fn parse_line_accepts_unquoted_value_at_end_and_before_next_field() {
    let parsed = parse_line("2026-12-09T17:30:02Z INFO start a=1 b=2").unwrap();
    assert_eq!(parsed.fields.len(), 2);
    assert_eq!(parsed.fields[1], ("b".to_string(), "2".to_string()));
}

#[test]
fn write_line_writes_one_newline_terminated_line() {
    let mut out: Vec<u8> = Vec::new();
    write_line(&mut out, &LogLine::new(t(), Level::Info, Event::Stop));
    assert_eq!(out, b"2026-12-09T17:30:02Z INFO stop\n");
}

#[test]
fn write_line_ignores_write_errors() {
    write_line(
        &mut FailingWriter,
        &LogLine::new(t(), Level::Info, Event::Stop),
    );
}
