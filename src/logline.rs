//! Structured, single-line log records: `<RFC3339 UTC Z> <LEVEL> <event> key=value ...`.
//!
//! Values are escaped so a record can never span lines or forge another record.

use std::fmt::{Display, Write as _};
use std::io::Write;

use crate::timefmt::{format_rfc3339, parse_rfc3339};
use crate::types::UtcMicros;

#[cfg(test)]
#[path = "logline_tests.rs"]
mod tests;

/// Severity of a log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    const ALL: [Level; 3] = [Level::Info, Level::Warn, Level::Error];

    /// The upper-case text written to the log.
    fn as_str(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

/// What happened; the vocabulary of the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Start,
    Status,
    Restart,
    Restarted,
    Skip,
    Deferred,
    Rate,
    Error,
    Stop,
}

impl Event {
    const ALL: [Event; 9] = [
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

    /// The lower-case text written to the log.
    fn as_str(self) -> &'static str {
        match self {
            Event::Start => "start",
            Event::Status => "status",
            Event::Restart => "restart",
            Event::Restarted => "restarted",
            Event::Skip => "skip",
            Event::Deferred => "deferred",
            Event::Rate => "rate",
            Event::Error => "error",
            Event::Stop => "stop",
        }
    }
}

/// One log record under construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    at: UtcMicros,
    level: Level,
    event: Event,
    /// Key and already-formatted (not yet escaped) value, in insertion order.
    fields: Vec<(&'static str, String)>,
}

impl LogLine {
    /// Starts a record with no fields.
    pub fn new(at: UtcMicros, level: Level, event: Event) -> LogLine {
        LogLine {
            at,
            level,
            event,
            fields: Vec::new(),
        }
    }

    /// Appends a `key=value` field.
    pub fn kv(mut self, key: &'static str, value: impl Display) -> LogLine {
        self.fields.push((key, value.to_string()));
        self
    }

    /// Appends `hint="..."` when a hint is present.
    pub fn hint(self, hint: Option<&'static str>) -> LogLine {
        match hint {
            Some(h) => self.kv("hint", h),
            None => self,
        }
    }

    /// Renders the record as a single line without a trailing newline.
    pub fn render(&self) -> String {
        let mut out = format!(
            "{} {} {}",
            format_rfc3339(self.at),
            self.level.as_str(),
            self.event.as_str()
        );
        for (key, value) in &self.fields {
            out.push(' ');
            out.push_str(key);
            out.push('=');
            push_value(&mut out, value);
        }
        out
    }
}

/// True when the value must be double-quoted.
fn needs_quotes(value: &str) -> bool {
    value.is_empty()
        || value
            .chars()
            .any(|c| c == ' ' || c == '"' || c == '\\' || c == '=' || c.is_ascii_control())
}

/// Appends `value`, quoted and escaped when necessary.
fn push_value(out: &mut String, value: &str) {
    if !needs_quotes(value) {
        out.push_str(value);
        return;
    }
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_ascii_control() => {
                // Writing to a String cannot fail.
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Writes one record plus a newline. Write errors are ignored: logging must never
/// take the daemon down.
pub fn write_line(w: &mut impl Write, line: &LogLine) {
    let _ = writeln!(w, "{}", line.render());
}

/// A record read back from the log (used by `--check`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLine {
    /// When the record was written.
    pub at: UtcMicros,
    pub level: Level,
    pub event: Event,
    /// Unescaped `key=value` fields in order.
    pub fields: Vec<(String, String)>,
}

/// Parses a line produced by [`LogLine::render`]; `None` if it is not one.
pub fn parse_line(s: &str) -> Option<ParsedLine> {
    let mut parts = s.splitn(4, ' ');
    let at = parse_rfc3339(parts.next().unwrap_or_default())?;
    let level_text = parts.next()?;
    let level = Level::ALL.into_iter().find(|l| l.as_str() == level_text)?;
    let event_text = parts.next()?;
    let event = Event::ALL.into_iter().find(|e| e.as_str() == event_text)?;
    let fields = parse_fields(parts.next().unwrap_or(""))?;
    Some(ParsedLine {
        at,
        level,
        event,
        fields,
    })
}

/// Parses the space-separated `key=value` tail of a line.
fn parse_fields(mut rest: &str) -> Option<Vec<(String, String)>> {
    let mut fields = Vec::new();
    while !rest.is_empty() {
        let (key, after_eq) = rest.split_once('=')?;
        if key.is_empty() || key.contains(' ') {
            return None;
        }
        let (value, after_value) = parse_value(after_eq)?;
        fields.push((key.to_string(), value));
        rest = match after_value {
            "" => "",
            more => more.strip_prefix(' ')?,
        };
    }
    Some(fields)
}

/// Parses one value (quoted or bare) and returns it with the unconsumed remainder.
fn parse_value(s: &str) -> Option<(String, &str)> {
    match s.strip_prefix('"') {
        Some(quoted) => parse_quoted(quoted),
        None => {
            let end = s.find(' ').unwrap_or(s.len());
            Some((s[..end].to_string(), &s[end..]))
        }
    }
}

/// Parses the inside of a quoted value (after the opening quote), undoing escapes.
fn parse_quoted(s: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &s[i + 1..])),
            '\\' => match chars.next()?.1 {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'x' => {
                    let hex = s.get(i + 2..i + 4)?;
                    let byte = u8::from_str_radix(hex, 16).ok()?;
                    // from_str_radix accepts a leading '+'; an escape must be two hex digits.
                    if hex.starts_with('+') {
                        return None;
                    }
                    out.push(char::from(byte));
                    chars.nth(1);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}
