use super::super::date_ms;

#[test]
fn a_date_reads_to_the_millisecond_with_its_offset() {
    // 2025-12-08T22:56:07Z.
    let base = 1_765_234_567_000;
    assert_eq!(date_ms("2025-12-08T22:56:07Z"), Some(base));
    assert_eq!(date_ms("2025-12-08T22:56:07.8Z"), Some(base + 800));
    assert_eq!(date_ms("2025-12-08T22:56:07.89Z"), Some(base + 890));
    assert_eq!(date_ms("2025-12-08T22:56:07.890Z"), Some(base + 890));
    // .NET keeps ticks (7 digits); a round timestamp is whole milliseconds: cut, not rounded.
    assert_eq!(date_ms("2025-12-08T22:56:07.8909999Z"), Some(base + 890));
    assert_eq!(date_ms("2025-12-08T23:56:07.890+01:00"), Some(base + 890));
    assert_eq!(date_ms("2025-12-08 22:56:07"), Some(base));
    assert_eq!(
        date_ms("2025-12-08"),
        Some(base - (22 * 3600 + 56 * 60 + 7) * 1000)
    );
    assert_eq!(date_ms("2025-12-08T22:56:07.8x"), None);
    assert_eq!(date_ms("2025-02-29"), None);
}

/// A date with a field short, long, signed or left over is refused, not read as another date.
#[test]
fn a_date_is_never_guessed() {
    let base = date_ms("2024-10-01T01:00:00Z");
    assert!(base.is_some());
    for same in [
        "2024-10-01t01:00:00z",
        "2024-10-01T01:00Z",
        "2024-10-01T01:00:00 Z",
        "2024-10-01T01:00:00.Z",
        "2024-10-01T06:00:00 +05:00",
        "2024-10-01-01:00",
    ] {
        assert_eq!(date_ms(same), base, "{same}");
    }
    assert_eq!(date_ms("2024-10-01Z"), date_ms("2024-10-01"));
    for bad in [
        "2024-10-01T10:00:00:99Z",
        "2024-+1-01T00:00:00Z",
        "+024-10-01T00:00:00Z",
        "2024-10-01T010:00:00Z",
        "2024-10-01T1:00:00Z",
        "2024-10-01T01:0:00Z",
        "2024-10-01T01:00:0Z",
        "2024-10-01T01:00:Z",
        "2024-10-01T10:+0Z",
        "2024-10-01T10Z",
        "2024-10-01T",
        "2024-10-01TZ",
        "2024-10-01T24:00:00Z",
        "2024-10-01T23:59:60Z",
        "2024-10-1",
        "2024-10-01T01:00:00.5.5Z",
    ] {
        assert_eq!(date_ms(bad), None, "{bad}");
    }
}

/// The offsets the mainnet Gateway takes and refuses (asked on 2026-12-27).
#[test]
fn an_offset_has_at_most_14_hours_and_under_60_minutes() {
    let at = |offset: &str| date_ms(&format!("2024-10-01T00:00:00{offset}"));
    let utc = at("Z").unwrap();
    for (offset, minutes) in [
        ("+14:00", 840),
        ("-14:00", -840),
        ("+1400", 840),
        ("+05:59", 359),
        ("+5:00", 300),
        ("+05", 300),
        ("+0530", 330),
        ("+530", 330),
        ("+05:3", 303),
    ] {
        assert_eq!(at(offset), Some(utc - minutes * 60_000), "{offset}");
    }
    for offset in [
        "+14:01",
        "+15:00",
        "+24:00",
        "+100:00",
        "+05:60",
        "+0560",
        "+05:030",
        "+005:00",
        "+05:",
        "+00000",
        "+",
        "+-5:00",
        "+ 5:00",
        "+05:30:00",
        "Z0",
        "+9223372036854775807:00",
        "-9223372036854775807:00",
        "+00:9223372036854775807",
    ] {
        assert_eq!(at(offset), None, "{offset}");
    }
    assert_eq!(date_ms("9999-12-31T23:59:59-01:00"), None);
    assert!(date_ms("9999-12-31T23:59:59Z").is_some());
    assert!(date_ms("0001-01-01T00:00:00+01:00").is_some());
}
