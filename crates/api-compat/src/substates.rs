//! The index's substates as they stood at a version: one substate, a map's entries (with the
//! version that last wrote each), and the payload of a field or an entry.

use radix_common::data::scrypto::{ScryptoDecode, ScryptoValue, scrypto_decode, scrypto_encode};
use radix_common::prelude::NodeId;
use radixd_index_store::{Store, Table, substate_key};
use radixd_ingest::entry_parts;

use crate::nf_data::DataError;

/// The substate stored under (`node`, `partition`, `key`) at `at`: `None` when there was none
/// then, or it was deleted.
///
/// # Errors
/// [`DataError`]: the store's, or a malformed row key.
pub(crate) fn substate_at(
    store: &Store,
    node: &NodeId,
    partition: u8,
    key: &[u8],
    at: u64,
) -> Result<Option<Vec<u8>>, DataError> {
    let prefix = [node.as_bytes(), &[partition][..], key].concat();
    let probe = substate_key(node.as_bytes(), partition, key, at);
    let Some((row_key, value)) = store.last_at_or_before(Table::Substate, &probe)? else {
        return Ok(None);
    };
    // Keys are SBOR (prefix-free) or one field byte: a row of this key is the prefix and a
    // version, nothing else.
    let ours = row_key
        .strip_prefix(&prefix[..])
        .is_some_and(|v| v.len() == 8);
    Ok((ours && !value.is_empty()).then_some(value))
}

/// A map entry: its key and the substate stored under it.
pub(crate) type MapEntry = (Vec<u8>, Vec<u8>);
/// A [`MapEntry`] with the version of its last write.
pub(crate) type DatedEntry = (Vec<u8>, u64, Vec<u8>);

/// A map partition's entries at `at`, each key's last write then (deleted ones left out), in
/// key order.
///
/// # Errors
/// [`DataError`]: the store's, or a malformed row key.
pub(crate) fn map_at(
    store: &Store,
    node: &NodeId,
    partition: u8,
    at: u64,
) -> Result<Vec<MapEntry>, DataError> {
    Ok(dated_map_at(store, node, partition, at)?
        .into_iter()
        .map(|(key, _, value)| (key, value))
        .collect())
}

/// [`map_at`] with the version of each key's last write.
pub(crate) fn dated_map_at(
    store: &Store,
    node: &NodeId,
    partition: u8,
    at: u64,
) -> Result<Vec<DatedEntry>, DataError> {
    let prefix = [node.as_bytes(), &[partition][..]].concat();
    let mut out: Vec<DatedEntry> = Vec::new();
    for (row_key, value) in store.scan_prefix(Table::Substate, &prefix)? {
        let rest = &row_key[prefix.len()..];
        let (key, version) = rest
            .split_at_checked(rest.len().checked_sub(8).ok_or(DataError::Malformed)?)
            .ok_or(DataError::Malformed)?;
        let version = u64::from_be_bytes(version.try_into().map_err(|_| DataError::Malformed)?);
        if version > at {
            continue;
        }
        // A key's rows come oldest first: a later one replaces the earlier.
        match out.last_mut() {
            Some((last, written, v)) if last == key => (*written, *v) = (version, value),
            _ => out.push((key.to_vec(), version, value)),
        }
    }
    out.retain(|(_, _, v)| !v.is_empty());
    Ok(out)
}

/// `Enum { _, [inner] }` (a versioned payload) → inner.
pub(crate) fn unversion(value: ScryptoValue) -> Option<ScryptoValue> {
    match value {
        ScryptoValue::Enum { fields, .. } if fields.len() == 1 => fields.into_iter().next(),
        _ => None,
    }
}

pub(crate) fn decode_value<T: ScryptoDecode>(value: &ScryptoValue) -> Option<T> {
    scrypto_decode(&scrypto_encode(value).ok()?).ok()
}

/// A field substate's payload (`FieldSubstate::V1 { payload, lock }`).
pub(crate) fn field_payload(substate: &[u8]) -> Option<ScryptoValue> {
    let ScryptoValue::Tuple { fields } = unversion(scrypto_decode(substate).ok()?)? else {
        return None;
    };
    fields.into_iter().next()
}

/// A versioned field's value.
pub(crate) fn field<T: ScryptoDecode>(substate: &[u8]) -> Option<T> {
    decode_value(&unversion(field_payload(substate)?)?)
}

/// A key-value entry's versioned value; `None` when the entry is empty or not one.
pub(crate) fn entry<T: ScryptoDecode>(substate: &[u8]) -> Option<T> {
    let (payload, _) = entry_parts(substate).ok()?;
    decode_value(&unversion(scrypto_decode(&payload?).ok()?)?)
}
