#![allow(clippy::unwrap_used, reason = "test")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::{cursor_bytes, cursor_text, is_base64, offset_cursor, page_bounds, read_offset};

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
fn base64_is_checked_as_dotnet_checks_it() {
    for good in ["", "AAAA", "AA==", "A A=\n=", "ab+/"] {
        assert!(is_base64(good), "{good}");
    }
    for bad in ["00", "zz", "A===", "AA=A", "ab-_", "AAAÁ"] {
        assert!(!is_base64(bad), "{bad}");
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

/// .NET's `Convert.TryFromBase64String` rule as written out by hand (whitespace ignored, whole
/// groups of four, at most two `=` and only at the end), the oracle for [`dotnet_base64`].
fn dotnet_rule(text: &str) -> bool {
    let chars: Vec<u8> = text
        .bytes()
        .filter(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .collect();
    if !chars.len().is_multiple_of(4) || !text.is_ascii() {
        return false;
    }
    let padding = chars.iter().rev().take_while(|b| **b == b'=').count();
    padding <= 2
        && chars[..chars.len() - padding]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'+' || *b == b'/')
}

/// Every text of up to 6 characters from letters, digits, `+ / =`, the four whitespace
/// characters, other ASCII and a non-ASCII letter: [`is_base64`] (what [`super::dotnet_base64`]
/// decodes) gives what the hand-written rule gives.
#[test]
fn engine_base64_agrees_with_the_hand_written_dotnet_rule() {
    const SYMBOLS: [char; 13] = [
        'A', 'Q', 'z', '9', '+', '/', '=', ' ', '\t', '\n', '\r', '-', 'é',
    ];
    let mut texts = vec![String::new()];
    let mut checked = 0u32;
    for _ in 0..6 {
        let mut longer = Vec::with_capacity(texts.len() * SYMBOLS.len());
        for text in &texts {
            assert_eq!(is_base64(text), dotnet_rule(text), "{text:?}");
            checked += 1;
            for symbol in SYMBOLS {
                longer.push(format!("{text}{symbol}"));
            }
        }
        texts = longer;
    }
    for text in &texts {
        assert_eq!(is_base64(text), dotnet_rule(text), "{text:?}");
    }
    assert!(checked + u32::try_from(texts.len()).unwrap() > 5_000_000);
}
