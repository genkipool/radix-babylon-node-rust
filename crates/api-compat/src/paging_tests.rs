#![allow(clippy::unwrap_used, reason = "test")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::{cursor_bytes, cursor_text, offset_cursor, page_bounds, read_offset};

#[test]
fn a_cursor_gives_back_the_bytes_it_was_made_of() {
    assert_eq!(cursor_text(b"\x00\xffa"), "AP9h");
    for bytes in [&b""[..], b"\x00", b"\x01\x02", b"\x00\xffa"] {
        assert_eq!(cursor_bytes(&cursor_text(bytes)).as_deref(), Some(bytes));
    }
    for other in ["AP9", "AP-h", "not a cursor"] {
        assert_eq!(cursor_bytes(other), None, "{other}");
    }
}

#[test]
fn cursors_are_read_as_the_gateway_reads_its_offset_cursor() {
    let b64 = |s: &str| STANDARD.encode(s);
    assert_eq!(read_offset(None), Some(0));
    assert_eq!(read_offset(Some("")), Some(0));
    assert_eq!(read_offset(Some("  ")), Some(0));
    assert_eq!(read_offset(Some(&b64(r#"{"o":5}"#))), Some(5));
    assert_eq!(read_offset(Some(&offset_cursor(200))), Some(200));
    assert_eq!(offset_cursor(100), b64(r#"{"o":100}"#));
    // Base64 that is not an offset cursor reads as none.
    for odd in [
        r#"{"x":5}"#,
        "[1]",
        "not json",
        r#"{"o":4294967296}"#,
        r#"{"o":1.5}"#,
        r#"{"o":1.0}"#,
        r#"{"o":true}"#,
        r#"{"o":"1.5"}"#,
        r#"{"o":1,"O":0}"#,
    ] {
        assert_eq!(read_offset(Some(&b64(odd))), Some(0), "{odd}");
    }
    assert_eq!(read_offset(Some(&b64(r#"{"o":"7"}"#))), Some(7));
    assert_eq!(read_offset(Some(&b64(r#"{"o":-3}"#))), Some(-3));
    // As the mainnet Gateway read them (2026-12-26).
    assert_eq!(read_offset(Some(&b64(r#"{"O":0,"o":" +1 "}"#))), Some(1));
    // .NET leaves whitespace out of base64; it wants the padding.
    let spaced = format!(" {} ", b64(r#"{"o":5}"#));
    assert_eq!(read_offset(Some(&spaced)), Some(5));
    assert_eq!(read_offset(Some("zz")), None);
    assert_eq!(read_offset(Some("AAA")), None);
    assert_eq!(read_offset(Some("AAAA")), Some(0));
}

#[test]
fn pages_are_cut_as_the_gateway_s_array_slice() {
    // (offset, limit, total) -> (start, end, total_count, next offset)
    let cut = |o, l, t| {
        let (s, e, c, next) = page_bounds(o, l, t);
        (s, e, c, next.map(|n| read_offset(Some(&n)).unwrap()))
    };
    assert_eq!(cut(0, 100, 3), (0, 3, 3, None));
    assert_eq!(cut(0, 2, 3), (0, 2, 3, Some(2)));
    assert_eq!(cut(2, 2, 3), (2, 3, 3, None));
    // Nothing on the page: the count is 0 too.
    assert_eq!(cut(3, 2, 3), (0, 0, 0, None));
    assert_eq!(cut(0, 100, 0), (0, 0, 0, None));
    // An offset below 0 is cut at the first entry.
    assert_eq!(cut(-1, 2, 3), (0, 1, 3, Some(1)));
    // Nothing on it either, yet a cursor: `offset + limit` is below the count, 0.
    assert_eq!(cut(-5, 2, 3), (0, 0, 0, Some(-3)));
    // C# adds in 32 bits: past i32::MAX the sums wrap, and the page is empty.
    let (s, e, c, next) = cut(i32::MAX - 1, 100, 3);
    assert_eq!((s, e, c), (0, 0, 0));
    assert_eq!(next, Some((i32::MAX - 1).wrapping_add(100)));
}
