//! UTC timestamp parsing and formatting without any date crate.
//!
//! Uses Howard Hinnant's days-from-civil / civil-from-days algorithms.

use crate::types::UtcMicros;

const SECS_PER_DAY: i64 = 86_400;

/// Parses `YYYY-MM-DD HH:MM:SS.mmm` (exactly 23 bytes, read as UTC).
pub fn parse_compact(s: &str) -> Option<UtcMicros> {
    let b = s.as_bytes();
    if b.len() != 23 || b[19] != b'.' {
        return None;
    }
    let secs = parse_civil(&b[..19], b' ')?;
    let millis = digits(&b[20..])?;
    Some(UtcMicros(secs * 1_000_000 + millis * 1000))
}

/// Parses `YYYY-MM-DDTHH:MM:SSZ` (exactly 20 bytes, UTC).
pub fn parse_rfc3339(s: &str) -> Option<UtcMicros> {
    let b = s.as_bytes();
    if b.len() != 20 || b[19] != b'Z' {
        return None;
    }
    Some(UtcMicros(parse_civil(&b[..19], b'T')? * 1_000_000))
}

/// Formats as `2026-12-09T17:30:02Z` (seconds precision).
pub fn format_rfc3339(t: UtcMicros) -> String {
    let (y, mo, d, h, mi, s) = civil_from_secs(t.secs());
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Formats as `2026-12-11 17:11:54+0000`, the shape `log show --start` accepts.
pub fn format_start_arg(t: UtcMicros) -> String {
    let (y, mo, d, h, mi, s) = civil_from_secs(t.secs());
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}+0000")
}

/// Parses the 19-byte `YYYY-MM-DD<sep>HH:MM:SS` prefix into epoch seconds.
fn parse_civil(b: &[u8], sep: u8) -> Option<i64> {
    if b[4] != b'-' || b[7] != b'-' || b[10] != sep || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let year = digits(&b[0..4])?;
    let month = digits(&b[5..7])?;
    let day = digits(&b[8..10])?;
    let hour = digits(&b[11..13])?;
    let minute = digits(&b[14..16])?;
    let second = digits(&b[17..19])?;
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    Some(days_from_civil(year, month, day) * SECS_PER_DAY + hour * 3600 + minute * 60 + second)
}

/// Reads `b` as a decimal number; `None` if any byte is not an ASCII digit.
fn digits(b: &[u8]) -> Option<i64> {
    b.iter().try_fold(0_i64, |acc, &c| {
        c.is_ascii_digit().then(|| acc * 10 + i64::from(c - b'0'))
    })
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days in `month` (1..=12) of `year`.
fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Splits epoch seconds into `(year, month, day, hour, minute, second)`.
fn civil_from_secs(secs: i64) -> (i64, i64, i64, i64, i64, i64) {
    let (y, mo, d) = civil_from_days(secs.div_euclid(SECS_PER_DAY));
    let rem = secs.rem_euclid(SECS_PER_DAY);
    (y, mo, d, rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
#[path = "timefmt_tests.rs"]
mod tests;
