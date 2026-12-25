//! Versioned payloads (`Enum { version, [value] }`): how the engine wraps a value it may later
//! change the layout of. Only the first version (variant 0) is read: a later one may lay its value
//! out differently, so it is refused, never read as if it were the first.

use radix_common::prelude::*;

use crate::NotAnEntry;

/// The value of a first-version payload; `None` for a later version or any other shape.
#[must_use]
pub fn unversion(value: ScryptoValue) -> Option<ScryptoValue> {
    match value {
        ScryptoValue::Enum {
            discriminator: 0,
            fields,
        } if fields.len() == 1 => fields.into_iter().next(),
        _ => None,
    }
}

/// [`unversion`] on SBOR, giving the value's own SBOR.
///
/// # Errors
/// [`NotAnEntry`] for a payload that is not a first-version value.
pub fn unversioned(payload: &[u8]) -> Result<Vec<u8>, NotAnEntry> {
    let value = scrypto_decode(payload).map_err(|_| NotAnEntry)?;
    scrypto_encode(&unversion(value).ok_or(NotAnEntry)?).map_err(|_| NotAnEntry)
}

/// [`unversioned`], decoded as `T`.
///
/// # Errors
/// [`NotAnEntry`] also when the value is not a `T`.
pub fn decode_versioned<T: ScryptoDecode>(payload: &[u8]) -> Result<T, NotAnEntry> {
    scrypto_decode(&unversioned(payload)?).map_err(|_| NotAnEntry)
}

#[cfg(test)]
#[path = "versioned_tests.rs"]
mod tests;
