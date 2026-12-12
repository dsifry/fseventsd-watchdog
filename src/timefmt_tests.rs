use super::*;

/// Test-only helper: formats an instant in the compact `YYYY-MM-DD HH:MM:SS.mmm` form.
fn format_compact(t: UtcMicros) -> String {
    let (y, mo, d, h, mi, s) = civil_from_secs(t.secs());
    let ms = t.0.rem_euclid(1_000_000) / 1000;
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{ms:03}")
}

#[test]
fn parses_observed_record() {
    assert_eq!(
        parse_compact("2026-12-11 14:23:50.325"),
        Some(UtcMicros(1_796_999_030_325_000))
    );
}

#[test]
fn rejects_bad_shapes() {
    for bad in [
        "2026-12-11 14:23:50.325000", // 6-digit fraction
        "2026-12-11 14:23:50",        // missing fraction
        "2026-12-11T14:23:50.325",    // T separator
        "2026-13-11 14:23:50.325",    // month 13
        "2026-00-11 14:23:50.325",    // month 0
        "2026-12-32 14:23:50.325",    // day 32
        "2026-12-00 14:23:50.325",    // day 0
        "2026-02-30 14:23:50.325",    // day beyond month
        "2023-02-29 14:23:50.325",    // not a leap year
        "2026-12-11 24:23:50.325",    // hour 24
        "2026-12-11 14:60:50.325",    // minute 60
        "2026-12-11 14:23:60.325",    // second 60
        "abcd-12-11 14:23:50.325",    // non-digits
        "2026-12-11 14:23:50.32x",    // non-digit in fraction
        "2026-1x-11 14:23:50.325",    // non-digit month
        "2026-12-1x 14:23:50.325",    // non-digit day
        "2026-12-11 1x:23:50.325",    // non-digit hour
        "2026-12-11 14:2x:50.325",    // non-digit minute
        "2026-12-11 14:23:5x.325",    // non-digit second
        "2026/12/11 14:23:50.325",    // wrong dash
        "2026-12-11 14-23:50.325",    // wrong colon
        "2026-12-11 14:23:50x325",    // wrong dot
        "2026-12-11 14:23:50.325 ",   // trailing char
        "é026-12-11 14:23:50.325",    // multi-byte, wrong shape
        "",
    ] {
        assert_eq!(parse_compact(bad), None, "{bad:?}");
    }
}

#[test]
fn leap_day_and_epoch() {
    assert_eq!(
        parse_compact("2024-02-29 00:00:00.000"),
        Some(UtcMicros(1_709_164_800_000_000))
    );
    assert_eq!(parse_compact("1970-01-01 00:00:00.000"), Some(UtcMicros(0)));
    assert!(parse_compact("2000-02-29 00:00:00.000").is_some());
    assert_eq!(parse_compact("1900-02-29 00:00:00.000"), None);
}

#[test]
fn rfc3339_round() {
    assert_eq!(
        format_rfc3339(UtcMicros(1_796_999_030_325_000)),
        "2026-12-11T14:23:50Z"
    );
}

#[test]
fn start_arg_has_utc_offset() {
    assert_eq!(
        format_start_arg(UtcMicros(1_796_999_030_325_000)),
        "2026-12-11 14:23:50+0000"
    );
}

#[test]
fn round_trip_property() {
    let start: i64 = 0;
    let end: i64 = 4_102_444_800_000_000; // 2100-01-01
    for i in 0..1000 {
        let x = start + (end - start) / 1000 * i + 123_456;
        let truncated = x - x.rem_euclid(1000);
        assert_eq!(
            parse_compact(&format_compact(UtcMicros(x))),
            Some(UtcMicros(truncated)),
            "{x}"
        );
    }
}

#[test]
fn rfc3339_parse_round_trip() {
    for secs in [0_i64, 1_709_164_800, 1_796_999_030, 4_102_444_799] {
        let t = UtcMicros(secs * 1_000_000);
        assert_eq!(parse_rfc3339(&format_rfc3339(t)), Some(t));
    }
}

#[test]
fn rfc3339_rejects_bad_shapes() {
    for bad in [
        "2026-12-11T14:23:50",      // missing Z
        "2026-12-11 14:23:50Z",     // space separator
        "2026-12-11T14:23:50.325Z", // fraction
        "2026-12-11T14:23:50+0000", // offset
        "2026-13-11T14:23:50Z",     // month 13
        "2026-12-11T14:23:5xZ",     // non-digit
        "2026-12-11T14:23:50Zx",    // trailing
        "",
    ] {
        assert_eq!(parse_rfc3339(bad), None, "{bad:?}");
    }
}
