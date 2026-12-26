use super::is_base64;

#[test]
fn base64_is_checked_as_dotnet_checks_it() {
    for good in ["", "AAAA", "AA==", "A A=\n=", "ab+/"] {
        assert!(is_base64(good), "{good}");
    }
    for bad in ["00", "zz", "A===", "AA=A", "ab-_", "AAAÁ"] {
        assert!(!is_base64(bad), "{bad}");
    }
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
