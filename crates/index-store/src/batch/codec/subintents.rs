//! The `Subintent` table's rows.

use super::{leading_version, version_then};

/// A `Subintent` value: the version that finalized it ‖ that transaction's intent hash.
#[must_use]
pub fn subintent_value(version: u64, intent_hash: &[u8; 32]) -> Vec<u8> {
    version_then(version, intent_hash)
}

/// A `Subintent` value back into (version, intent hash); `None` when malformed.
#[must_use]
pub fn decode_subintent(value: &[u8]) -> Option<(u64, [u8; 32])> {
    let (version, intent_hash) = leading_version(value)?;
    Some((version, intent_hash.try_into().ok()?))
}
