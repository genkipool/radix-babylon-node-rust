//! `/state/key-value-store/keys` and `/state/key-value-store/data`: a key-value store's keys
//! and entries as they stood at a version, written as the Gateway writes them
//! (`KeyValueStoreQueries`): each key and value as hex and as programmatic JSON, read with the
//! store's key and value types.
//!
//! The Gateway's rules. Keys: the store's key definitions from the newest first sighting down
//! (ties: the later one in its transaction first), at most 50 000 of them read per page, those
//! whose entry was removed or emptied by then left out; `total_count` the store's entries
//! holding a value then, given with an empty page too; a next cursor at the row after the page,
//! or past the last definition read when the read limit ends the page first. Data: the asked
//! keys, each once, in the order asked; keys never written by then, or removed or emptied,
//! left out.
//!
//! Known differences: the cursor is this index's own; an index seeded from a node's state dates
//! a key whose creating receipt it could not read (pruned, or past the seed's scan) by its
//! entry's last write, and orders such keys first seen together by their hash prefix, as the
//! node stores them (see the seed's report).

use std::collections::HashSet;

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::scrypto_decode;
use radix_common::prelude::{GenericSubstitution, LocalTypeId, NodeId, VersionedScryptoSchema};
use radixd_index_store::{Store, StoreError, Table, decode_kv_entry, decode_nf_mint_order_key};

use crate::model::{KeyValueStoreDataItem, KeyValueStoreKeyItem, ScryptoSborValue};
use crate::nf_data::{DataError, substitution_schema};
use crate::sbor_json::programmatic_json;

/// The most key definitions one page reads (the Gateway's `MaxDefinitionsLookupLimit`).
pub const DEFINITIONS_READ_LIMIT: usize = 50_000;

/// Rows read from the index at a time while filling a page.
const READ_BATCH: usize = 256;

/// Why a key-value store does not read.
#[derive(Debug)]
pub enum KvError {
    Data(DataError),
    /// A cursor this route did not give.
    BadCursor,
}

impl From<DataError> for KvError {
    fn from(e: DataError) -> Self {
        Self::Data(e)
    }
}

impl From<StoreError> for KvError {
    fn from(e: StoreError) -> Self {
        Self::Data(DataError::Store(e))
    }
}

/// An entry at a version: its last write's version, its value (`None` when removed or
/// emptied) and its lock.
type Entry = (u64, Option<Vec<u8>>, bool);

/// A schema and the type in it.
type Typed = (VersionedScryptoSchema, LocalTypeId);

/// A store's key and value types, read once they are needed.
struct Types<'a> {
    store: &'a Store,
    kv: &'a NodeId,
    read: Option<(Typed, Typed)>,
}

impl Types<'_> {
    fn get(&mut self) -> Result<&(Typed, Typed), DataError> {
        if self.read.is_none() {
            let row = self
                .store
                .lookup(Table::KvType, self.kv.as_bytes())?
                .ok_or(DataError::Malformed)?;
            let (key, value): (GenericSubstitution, GenericSubstitution) =
                scrypto_decode(&row).map_err(|_| DataError::Malformed)?;
            self.read = Some((
                substitution_schema(self.store, self.kv, &key)?,
                substitution_schema(self.store, self.kv, &value)?,
            ));
        }
        self.read.as_ref().ok_or(DataError::Malformed)
    }
}

fn sbor_value(
    payload: &[u8],
    (schema, type_id): &Typed,
    enc: &AddressBech32Encoder,
) -> Result<ScryptoSborValue, DataError> {
    Ok(ScryptoSborValue {
        raw_hex: hex::encode(payload),
        programmatic_json: programmatic_json(payload, schema, *type_id, enc)
            .ok_or(DataError::Malformed)?,
    })
}

/// Whether the index holds the store (its types, written when it was created or seeded).
///
/// # Errors
/// The store's.
pub fn kv_known(store: &Store, kv: &NodeId) -> Result<bool, StoreError> {
    Ok(store.lookup(Table::KvType, kv.as_bytes())?.is_some())
}

/// An entry as it stood at `at`: its last write's version, its value (`None` when removed or
/// emptied) and its lock; `None` before its first write.
fn entry_at(store: &Store, kv: &NodeId, key: &[u8], at: u64) -> Result<Option<Entry>, DataError> {
    entry_in(store, Table::KvEntry, kv, key, at)
}

/// [`entry_at`] in `table` (node ‖ key ‖ version → [`decode_kv_entry`]).
pub(crate) fn entry_in(
    store: &Store,
    table: Table,
    node: &NodeId,
    key: &[u8],
    at: u64,
) -> Result<Option<Entry>, DataError> {
    let prefix = [node.as_bytes(), key].concat();
    let probe = [&prefix[..], &at.to_be_bytes()].concat();
    let Some((row_key, row)) = store.last_at_or_before(table, &probe)? else {
        return Ok(None);
    };
    // SBOR values are prefix-free: a row of this key is the prefix and a version, nothing else.
    let Some(version) = row_key
        .strip_prefix(&prefix[..])
        .and_then(|v| <[u8; 8]>::try_from(v).ok())
        .map(u64::from_be_bytes)
    else {
        return Ok(None);
    };
    let (value, locked) = decode_kv_entry(&row).ok_or(DataError::Malformed)?;
    Ok(Some((version, value.map(<[u8]>::to_vec), locked)))
}

/// The store's count of entries holding a value at `at`.
///
/// # Errors
/// [`DataError`].
pub fn count_at(store: &Store, kv: &NodeId, at: u64) -> Result<u64, DataError> {
    count_in(store, Table::KvCount, kv, at)
}

/// [`count_at`] in `table` (node ‖ version → count).
pub(crate) fn count_in(
    store: &Store,
    table: Table,
    node: &NodeId,
    at: u64,
) -> Result<u64, DataError> {
    let probe = [node.as_bytes(), &at.to_be_bytes()[..]].concat();
    match store.last_at_or_before(table, &probe)? {
        Some((key, value)) if key.starts_with(node.as_bytes()) => value
            .try_into()
            .map(u64::from_be_bytes)
            .map_err(|_| DataError::Malformed),
        _ => Ok(0),
    }
}

/// A next cursor: whether it starts at its row (0) or past it (1), then the row's key past the
/// store.
fn cursor_text(past: bool, row: &[u8]) -> String {
    hex::encode([&[u8::from(past)][..], row].concat())
}

/// A cursor read back: (its row's full key, whether to start past it).
fn read_cursor(node: &NodeId, cursor: &str) -> Result<(Vec<u8>, bool), KvError> {
    let bytes = hex::decode(cursor).map_err(|_| KvError::BadCursor)?;
    let (&past, rest) = bytes.split_first().ok_or(KvError::BadCursor)?;
    // First sighting (8) and place (4), then a key.
    if past > 1 || rest.len() <= 12 {
        return Err(KvError::BadCursor);
    }
    Ok(([node.as_bytes(), rest].concat(), past == 1))
}

/// A page of the store's keys at `at`: (`total_count`, items, next cursor).
///
/// # Errors
/// [`KvError::BadCursor`] for a cursor that is not one of this route's, or [`DataError`].
pub fn keys_page(
    store: &Store,
    enc: &AddressBech32Encoder,
    kv: &NodeId,
    at: u64,
    paging: (Option<&str>, usize),
) -> Result<KeysPage, KvError> {
    keys_page_reading(store, enc, kv, at, paging, DEFINITIONS_READ_LIMIT)
}

/// A page of keys: (`total_count`, items, next cursor).
pub type KeysPage = (u64, Vec<KeyValueStoreKeyItem>, Option<String>);

/// [`keys_page`], reading at most `read_limit` key definitions.
fn keys_page_reading(
    store: &Store,
    enc: &AddressBech32Encoder,
    kv: &NodeId,
    at: u64,
    paging: (Option<&str>, usize),
    read_limit: usize,
) -> Result<KeysPage, KvError> {
    let mut types = Types {
        store,
        kv,
        read: None,
    };
    let tables = (Table::KvKeyOrder, Table::KvEntry);
    let (items, next) = definitions_page(
        store,
        tables,
        kv,
        at,
        paging,
        read_limit,
        |key, written, _, _| {
            let (key_type, _) = types.get()?;
            Ok(KeyValueStoreKeyItem {
                key: sbor_value(key, key_type, enc)?,
                last_updated_at_state_version: written,
            })
        },
    )?;
    Ok((count_at(store, kv, at)?, items, next))
}

/// A page of a node's map entries at `at`, as the Gateway pages key-value stores' keys and
/// metadata (see the module's notes): `tables` the node's keys in first-seen order (node ‖
/// first seen ‖ place ‖ key) and its entries (node ‖ key ‖ version); `item` writes an entry
/// holding a value (its key, last write, value and lock). Gives the items and the next cursor.
///
/// # Errors
/// [`KvError::BadCursor`] for a cursor that is not one of this route's, or `item`'s.
pub(crate) fn definitions_page<T>(
    store: &Store,
    (order, entries): (Table, Table),
    node: &NodeId,
    at: u64,
    (cursor, limit): (Option<&str>, usize),
    read_limit: usize,
    mut item: impl FnMut(&[u8], u64, &[u8], bool) -> Result<T, KvError>,
) -> Result<(Vec<T>, Option<String>), KvError> {
    let prefix = node.as_bytes();
    let (mut from, mut skip) = match cursor {
        None => (None, None),
        Some(text) => {
            let (key, past) = read_cursor(node, text)?;
            (Some(key.clone()), past.then_some(key))
        }
    };
    let (mut read, mut numbered) = (0usize, 0usize);
    let mut items = Vec::new();
    let mut next = None;
    'page: loop {
        let rows = store.scan_prefix_rev(order, prefix, from.as_deref(), READ_BATCH)?;
        let full = rows.len() == READ_BATCH;
        let last = rows.last().map(|(key, _)| key.clone());
        for (row, _) in rows {
            if skip.as_ref() == Some(&row) {
                continue;
            }
            read += 1;
            let is_last = read == read_limit;
            let (_, _, _, key) = decode_nf_mint_order_key(&row).ok_or(DataError::Malformed)?;
            let past_node = row.get(prefix.len()..).ok_or(DataError::Malformed)?;
            // A key first written after `at` has no entry then: not a row of the page.
            if let Some((written, value, locked)) = entry_in(store, entries, node, key, at)?
                && (value.is_some() || is_last)
            {
                numbered += 1;
                if numbered == limit.saturating_add(1) {
                    next = Some(cursor_text(false, past_node));
                    break 'page;
                }
                if let Some(value) = value {
                    items.push(item(key, written, &value, locked)?);
                }
                if is_last {
                    next = Some(cursor_text(true, past_node));
                }
            }
            if is_last {
                break 'page;
            }
        }
        if !full {
            break;
        }
        skip.clone_from(&last);
        from = last;
    }
    Ok((items, next))
}

/// The asked keys' entries at `at`, each key once, in the order asked; keys without a value
/// then are left out.
///
/// # Errors
/// [`DataError`].
pub fn read_entries(
    store: &Store,
    enc: &AddressBech32Encoder,
    kv: &NodeId,
    keys: &[Vec<u8>],
    at: u64,
) -> Result<Vec<KeyValueStoreDataItem>, DataError> {
    let mut types = Types {
        store,
        kv,
        read: None,
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for key in keys {
        if !seen.insert(key) {
            continue;
        }
        let Some((written, Some(value), locked)) = entry_at(store, kv, key, at)? else {
            continue;
        };
        let (key_type, value_type) = types.get()?;
        out.push(KeyValueStoreDataItem {
            key: sbor_value(key, key_type, enc)?,
            value: sbor_value(&value, value_type, enc)?,
            last_updated_at_state_version: written,
            is_locked: locked,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "kv_tests.rs"]
mod tests;
