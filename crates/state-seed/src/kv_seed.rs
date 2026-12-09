//! Key-value stores in the seed: each entry read from the node's state, then dated by the
//! receipts.
//!
//! The state gives an entry's value and its leaf's version, its last write as the state tree
//! saw it; the tree also rewrites leaves whose value does not change, which the Gateway does not
//! count as an update. The substate pass writes each entry to `kv_key`, provisionally: the leaf's
//! version, an unknown place, and the entry. The check that follows reads the receipt at that
//! version: one writing the entry confirms it, and one creating it gives the key's first
//! sighting and its place among that transaction's new keys. Entries it does not settle are
//! looked for in the receipts read back from the tip, within the scan budget. Then each entry's
//! `kv_key`, `kv_key_order` and `kv_entry` rows are written as found.

use std::collections::{BTreeMap, HashMap};

use radix_common::crypto::hash;
use radix_common::prelude::NodeId;
use radixd_index_store::{
    MINT_PLACE_UNKNOWN, Table, kv_entry_value, nf_mint_order_key, nf_mint_value,
};
use radixd_ingest::{KV_ENTRIES_PARTITION, kv_writes};

use super::{
    Chunked, KvEntry, SeedError, SeedFailure, SeedReport, decoded_receipt, node_key, pieces,
};
use crate::node_db::NodeDb;
use radixd_index_store::Store;

/// A row: its key and value.
type Row = (Vec<u8>, Vec<u8>);

/// Length of a provisional `kv_key` value's head: version (8) and place (4).
const HEAD: usize = 12;

/// A key-value store's entry as it stands, at its leaf's version, provisionally in `kv_key`
/// (see the module's notes); and the store's count of entries holding a value.
pub(super) fn kv_rows(
    node: &NodeDb,
    tip: u64,
    KvEntry {
        store,
        key,
        sort,
        value,
        locked,
    }: KvEntry,
    kv_count: &mut Option<(NodeId, u64)>,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    // A store's entries come together: its count is done when another store's begin.
    if kv_count.is_some_and(|(counted, _)| counted != store) {
        count_row(tip, kv_count.take(), out, report)?;
    }
    kv_count.get_or_insert((store, 0)).1 += u64::from(value.is_some());
    report.kv_entries += 1;
    let leaf = node.upsert_version(tip, (node_key(&store), KV_ENTRIES_PARTITION, sort))?;
    out.push((
        Table::KvKey,
        [store.as_bytes(), &key[..]].concat(),
        [
            nf_mint_value(leaf, MINT_PLACE_UNKNOWN),
            kv_entry_value(value.as_deref(), locked),
        ]
        .concat(),
    ))?;
    Ok(())
}

/// A key-value store's count of entries holding a value, at the tip (none for a store with
/// none: a count is 0 until its first row).
pub(super) fn count_row(
    tip: u64,
    count: Option<(NodeId, u64)>,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let Some((store, count)) = count.filter(|(_, c)| *c > 0) else {
        return Ok(());
    };
    report.kv_counts += 1;
    out.push((
        Table::KvCount,
        [store.as_bytes(), &tip.to_be_bytes()[..]].concat(),
        count.to_be_bytes().to_vec(),
    ))?;
    Ok(())
}

/// What is known of an entry while it is checked: its leaf's version, its last real write, and
/// its key's first sighting and place.
#[derive(Debug, Clone, Copy)]
struct Dating {
    leaf: u64,
    last: Option<u64>,
    first: Option<(u64, u32)>,
}

/// One receipt's key-value writes, store ‖ key → the write's place among the receipt's
/// creating writes (`None`: not a creation).
fn receipt_writes(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    version: u64,
) -> Result<HashMap<Vec<u8>, Option<u32>>, SeedFailure> {
    let writes = kv_writes(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    let mut place = 0u32;
    let mut out = HashMap::with_capacity(writes.len());
    for write in writes {
        let created = write.created.then(|| {
            place += 1;
            place - 1
        });
        out.insert([write.store.as_bytes(), &write.key[..]].concat(), created);
    }
    Ok(out)
}

/// Applies one receipt at `version` to an entry's dating: a write at or below its leaf is its
/// last real write if none was found yet, and a creation gives its first sighting.
fn apply(dating: &mut Dating, version: u64, created: Option<u32>) {
    if version > dating.leaf {
        return;
    }
    if dating.last.is_none() {
        dating.last = Some(version);
    }
    if let Some(place) = created
        && dating.first.is_none()
    {
        dating.first = Some((version, place));
    }
}

/// Checks every seeded entry against the receipts (see the module's notes) and writes its rows.
pub(super) fn verify_kv_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let mut pending: HashMap<Vec<u8>, Dating> = HashMap::new();
    for piece in pieces(store, Table::KvKey) {
        let mut by_leaf: BTreeMap<u64, Vec<Row>> = BTreeMap::new();
        for (key, value) in piece? {
            let leaf = value
                .get(..8)
                .and_then(|v| <[u8; 8]>::try_from(v).ok())
                .map(u64::from_be_bytes)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed kv_key value".into()))?;
            by_leaf.entry(leaf).or_default().push((key, value));
        }
        for (leaf, entries) in by_leaf {
            let writes = match decoded_receipt(node, leaf)? {
                Some(receipt) => receipt_writes(&receipt, leaf)?,
                None => HashMap::new(),
            };
            for (key, value) in entries {
                let mut dating = Dating {
                    leaf,
                    last: None,
                    first: None,
                };
                if let Some(created) = writes.get(&key) {
                    apply(&mut dating, leaf, *created);
                }
                if dating.last.is_some() && dating.first.is_some() {
                    write_entry(&key, &value, dating, &mut out, report)?;
                } else {
                    pending.insert(key, dating);
                }
            }
        }
    }
    let top = pending.values().map(|d| d.leaf).max();
    let mut read = 0u64;
    if let Some(top) = top.filter(|_| rewrite_scan > 0) {
        let mut open = pending.len();
        node.receipts_back(top, |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            read += 1;
            for (key, created) in receipt_writes(&receipt, version)? {
                if let Some(dating) = pending.get_mut(&key) {
                    let was_open = dating.first.is_none();
                    apply(dating, version, created);
                    if was_open && dating.first.is_some() {
                        open -= 1;
                    }
                }
            }
            Ok(open == 0 || read >= rewrite_scan)
        })?;
    }
    report.kv_scan_versions = read;
    for (key, dating) in pending {
        let value = store
            .lookup(Table::KvKey, &key)?
            .ok_or_else(|| SeedFailure::NodeLayout("a kv_key row went missing".into()))?;
        write_entry(&key, &value, dating, &mut out, report)?;
    }
    out.flush()?;
    Ok(())
}

/// Where a key sorts among the keys first seen with it: its place, or, unknown, its hash's
/// first bytes. The Gateway numbers a transaction's new keys as the node stores them, by the
/// hash prefix of their sort key (seen on Stokenet's keys first seen before its receipts),
/// which this follows.
fn order_place(place: u32, item: &[u8]) -> u32 {
    if place != MINT_PLACE_UNKNOWN {
        return place;
    }
    let digest = hash(item);
    let mut head = [0u8; 4];
    head.copy_from_slice(&digest.0[..4]);
    u32::from_be_bytes(head)
}

/// An entry's final rows: its first sighting in `kv_key` and `kv_key_order` (its last known
/// write, place unknown, when no creation was found) and its value in `kv_entry` at its last
/// write (the leaf's when none was found).
fn write_entry(
    key: &[u8],
    provisional: &[u8],
    dating: Dating,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let entry = provisional
        .get(HEAD..)
        .ok_or_else(|| SeedFailure::NodeLayout("a malformed kv_key value".into()))?;
    let last = match dating.last {
        Some(last) if last == dating.leaf => {
            report.kv_versions_confirmed += 1;
            last
        }
        Some(last) => {
            report.kv_versions_corrected += 1;
            last
        }
        None => {
            report.kv_versions_unverifiable += 1;
            dating.leaf
        }
    };
    let (first, place) = match dating.first {
        Some(first) => {
            report.kv_first_seen_known += 1;
            first
        }
        None => {
            report.kv_first_seen_unknown += 1;
            (last, MINT_PLACE_UNKNOWN)
        }
    };
    let (store, item) = key
        .split_at_checked(30)
        .ok_or_else(|| SeedFailure::NodeLayout("a kv_key key is not a store and a key".into()))?;
    out.push((Table::KvKey, key.to_vec(), nf_mint_value(first, place)))?;
    out.push((
        Table::KvKeyOrder,
        nf_mint_order_key(store, first, order_place(place, item), item),
        Vec::new(),
    ))?;
    out.push((
        Table::KvEntry,
        [key, &last.to_be_bytes()[..]].concat(),
        entry.to_vec(),
    ))?;
    Ok(())
}

#[cfg(test)]
#[path = "kv_seed_tests.rs"]
mod tests;
