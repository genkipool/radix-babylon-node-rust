//! Base64 as the Gateway's .NET reads it.

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::{DecodePaddingMode, Engine};

/// Base64 as .NET's `Convert.FromBase64String` reads it: the standard alphabet, padded, with
/// whitespace anywhere left out and stray bits after the last byte ignored.
pub(crate) fn dotnet_base64(text: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
    );
    let compact: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
        .collect();
    LENIENT.decode(compact).ok()
}

/// `Convert.TryFromBase64String`'s check, which a request's cursor must pass: [`dotnet_base64`]
/// reads it.
pub(crate) fn is_base64(text: &str) -> bool {
    dotnet_base64(text).is_some()
}

#[cfg(test)]
#[path = "dotnet_base64_tests.rs"]
mod tests;
