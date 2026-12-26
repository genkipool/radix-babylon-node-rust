#![allow(clippy::unwrap_used, reason = "test")]

use super::{read_start, start_json};
use crate::paging::cursor_text;

/// As the mainnet Gateway read them (asked 2026-12-26), but for three it was not asked: an array, an
/// `id` below 0 and one past 32 bits, where no place is.
#[test]
fn a_cursor_is_read_as_the_gateway_reads_it() {
    let start = |json: &str| read_start(Some(&cursor_text(json.as_bytes())));
    for (json, expected) in [
        (r#"{"sv":2,"id":7}"#, (2, 7)),
        (r#"{"sv":"2"}"#, (2, 0)),
        (r#"{"SV":2}"#, (2, 0)),
        (r#"{"sv":2.0}"#, (2, 0)),
        (r#"{"sv":2,"id":"x"}"#, (0, 0)),
        (r#"{"sv":2,"id":null}"#, (0, 0)),
        (r#"{"sv":2.5}"#, (2, 0)),
        (r#"{"sv":3.5}"#, (4, 0)),
        (r#"{"sv":"2.5"}"#, (0, 0)),
        (r#"{"sv":null}"#, (0, 0)),
        (r#"{"sv":-5,"id":3}"#, (0, 0)),
        ("{}", (0, 0)),
        ("[]", (0, 0)),
        ("zzz", (0, 0)),
        (r#"{"sv":2,"id":-1}"#, (2, 0)),
        (r#"{"sv":2,"id":4294967296}"#, (3, 0)),
    ] {
        assert_eq!(start(json), expected, "{json}");
    }
    assert_eq!(read_start(None), (0, 0));
    assert_eq!(read_start(Some("")), (0, 0));
    assert_eq!(read_start(Some("%%")), (0, 0));
}

#[test]
fn a_cursor_written_reads_back() {
    for start in [(1, 0), (2, 7), (580_095_803, 4_294_967_295)] {
        let text = cursor_text(&start_json(start.0, start.1));
        assert_eq!(read_start(Some(&text)), start);
    }
}
