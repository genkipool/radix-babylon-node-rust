//! The mint and data versions check: each id's mint and its data's last write, read back in
//! the receipts when the state tree only shows a rewrite.

use std::collections::{BTreeMap, HashMap, HashSet};

use radixd_index_store::{
    Store, StoreError, Table, decode_first_seen, first_seen_value, versioned_key,
};
use radixd_ingest::{minted_ids, nf_data_writes};

use crate::chunked::{Chunked, pieces};
use crate::node_db::NodeDb;
use crate::rules::SeedError;
use crate::{SeedFailure, SeedReport, decoded_receipt};

use crate::pending::{Budget, Pending, PendingTag};

/// Data moves applied per atomic write.
const MOVE_CHUNK: usize = 1_000;

/// Data moves (table, from key, to key) applied `chunk` at a time, each chunk in one atomic
/// write, so a long read-back never holds them all.
struct Moves<'a> {
    store: &'a Store,
    moves: Vec<(Table, Vec<u8>, Vec<u8>)>,
    chunk: usize,
}

impl<'a> Moves<'a> {
    fn new(store: &'a Store, chunk: usize) -> Self {
        Moves {
            store,
            moves: Vec::new(),
            chunk,
        }
    }

    fn push(&mut self, one: (Table, Vec<u8>, Vec<u8>)) -> Result<(), StoreError> {
        self.moves.push(one);
        if self.moves.len() >= self.chunk {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), StoreError> {
        self.store.seed_moves(&self.moves)?;
        self.moves.clear();
        Ok(())
    }
}

/// What a receipt mints: each id's `nf_mint` key (resource ‖ id) and its place among the
/// receipt's mints.
fn mint_events(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    version: u64,
) -> Result<HashMap<Vec<u8>, u32>, SeedFailure> {
    let minted = minted_ids(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    Ok((0u32..)
        .zip(minted)
        .map(|(place, (resource, id))| ([resource.as_bytes(), &id[..]].concat(), place))
        .collect())
}

/// What a receipt writes to ids' data: each id's `nf_mint` key (resource ‖ id).
fn data_events(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    version: u64,
) -> Result<HashSet<Vec<u8>>, SeedFailure> {
    let written = nf_data_writes(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    Ok(written
        .into_iter()
        .map(|(resource, id, _)| [resource.as_bytes(), &id[..]].concat())
        .collect())
}

/// Checks every seeded mint version (its leaf's) against the receipt at that version, taking
/// the id's place among that receipt's mints; the ones whose leaf was written since are read
/// back to the receipt that minted them. Each id's data version (the same leaf) is checked in
/// the same reads: kept where that receipt writes the data, else moved back to the last
/// receipt that did, found reading back before the mint (a mint writes the data).
pub(super) fn verify_mint_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    budget: &Budget,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut pending = Pending::new(store, budget, PendingTag::Mint)?;
    let mut data_pending = Pending::new(store, budget, PendingTag::MintData)?;
    let mut top = None;
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::NfMint) {
        let mut by_version: BTreeMap<u64, Vec<Vec<u8>>> = BTreeMap::new();
        for (key, value) in piece? {
            let (version, _) = decode_first_seen(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed nf_mint value".into()))?;
            by_version.entry(version).or_default().push(key);
        }
        for (version, keys) in by_version {
            let Some(receipt) = decoded_receipt(node, version)? else {
                report.mint_versions_unverifiable += keys.len() as u64;
                report.data_versions_unverifiable += keys.len() as u64;
                continue;
            };
            let events = mint_events(&receipt, version)?;
            let data = data_events(&receipt, version)?;
            for key in keys {
                if data.contains(&key) {
                    report.data_versions_confirmed += 1;
                } else {
                    top = top.max(Some(version));
                    data_pending.insert(key.clone(), version)?;
                }
                match events.get(&key) {
                    Some(place) => {
                        report.mint_versions_confirmed += 1;
                        out.push((Table::NfMint, key, first_seen_value(version, *place)))?;
                    }
                    None => {
                        top = top.max(Some(version));
                        pending.insert(key, version)?;
                    }
                }
            }
        }
    }
    let mut read = 0u64;
    let mut moves = Moves::new(store, MOVE_CHUNK);
    if let Some(top) = top.filter(|_| rewrite_scan > 0) {
        node.receipts_back(top, |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            read += 1;
            for (key, place) in mint_events(&receipt, version)? {
                if pending.update(&key, |leaf| *leaf > version)? == Some(true) {
                    pending.remove(&key)?;
                    report.mint_versions_corrected += 1;
                    out.push((Table::NfMint, key, first_seen_value(version, place)))?;
                }
            }
            if !data_pending.is_empty() {
                for key in data_events(&receipt, version)? {
                    // A write at or after the leaf would contradict it: only a pending id
                    // written before its leaf is moved back.
                    let leaf =
                        data_pending.update(&key, |leaf| (*leaf > version).then_some(*leaf))?;
                    if let Some(Some(leaf)) = leaf {
                        data_pending.remove(&key)?;
                        report.data_versions_corrected += 1;
                        moves.push(data_move(&key, leaf, version))?;
                    }
                }
            }
            Ok((pending.is_empty() && data_pending.is_empty()) || read >= rewrite_scan)
        })?;
    }
    report.mint_scan_versions = read;
    report.mint_versions_unverifiable += pending.len();
    report.data_versions_unverifiable += data_pending.len();
    pending.clear()?;
    data_pending.clear()?;
    out.flush()?;
    moves.flush()?;
    Ok(())
}

/// The move of an id's data row (`nf_mint` key `key`) from its leaf's version to its last real
/// write.
fn data_move(key: &[u8], leaf: u64, real: u64) -> (Table, Vec<u8>, Vec<u8>) {
    let at = |v: u64| versioned_key(key, v);
    (Table::NfData, at(leaf), at(real))
}

#[cfg(test)]
#[path = "mints_tests.rs"]
mod tests;
