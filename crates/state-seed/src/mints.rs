//! The mint and data versions check: each id's mint and its data's last write, read back in
//! the receipts when the state tree only shows a rewrite.

use std::collections::{BTreeMap, HashMap, HashSet};

use radixd_index_store::{
    Store, StoreError, Table, decode_first_seen, first_seen_value, node_entry_key, versioned_key,
};
use radixd_ingest::{minted_ids, nf_data_writes};

use crate::chunked::{Chunked, pieces};
use crate::node_db::NodeDb;
use crate::pending::{Budget, Pending, PendingTag};
use crate::receipt_pass::{Source, Wanted};
use crate::rules::SeedError;
use crate::{SeedFailure, SeedReport, decoded_receipt};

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
pub(super) fn mint_events(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    version: u64,
) -> Result<HashMap<Vec<u8>, u32>, SeedFailure> {
    let minted = minted_ids(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    Ok((0u32..)
        .zip(minted)
        .map(|(place, (resource, id))| (node_entry_key(resource.as_bytes(), &id), place))
        .collect())
}

/// What a receipt writes to ids' data: each id's `nf_mint` key (resource ‖ id).
pub(super) fn data_events(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    version: u64,
) -> Result<HashSet<Vec<u8>>, SeedFailure> {
    let written = nf_data_writes(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    Ok(written
        .into_iter()
        .map(|(resource, id, _)| node_entry_key(resource.as_bytes(), &id))
        .collect())
}

/// Ids whose leaf was written after their mint, or by something other than their data's last
/// write, until the receipts that did.
pub(super) struct Mints<'s> {
    pending: Pending<'s, u64>,
    data: Pending<'s, u64>,
    out: Chunked<'s>,
    moves: Moves<'s>,
}

impl<'s> Mints<'s> {
    /// Checks every seeded mint version (its leaf's) against the receipt at that version, taking
    /// the id's place among that receipt's mints; the ones whose leaf was written since wait for
    /// the receipt that minted them. Each id's data version (the same leaf) is checked in the
    /// same reads: kept where that receipt writes the data, else it waits for the last receipt
    /// that did (at the latest, a mint writes the data).
    pub(super) fn settle(
        from: Source<'_, 's>,
        report: &mut SeedReport,
    ) -> Result<Self, SeedFailure> {
        let Source {
            node,
            store,
            budget,
        } = from;
        let mut pending = Pending::new(store, budget, PendingTag::Mint)?;
        let mut data_pending = Pending::new(store, budget, PendingTag::MintData)?;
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
                        data_pending.insert(key.clone(), version)?;
                    }
                    match events.get(&key) {
                        Some(place) => {
                            report.mint_versions_confirmed += 1;
                            out.push((Table::NfMint, key, first_seen_value(version, *place)))?;
                        }
                        None => {
                            pending.insert(key, version)?;
                        }
                    }
                }
            }
        }
        Ok(Self {
            pending,
            data: data_pending,
            out,
            moves: Moves::new(store, MOVE_CHUNK),
        })
    }

    pub(super) fn want(&mut self, wanted: &mut Wanted) -> Result<(), SeedFailure> {
        self.pending.want(wanted)?;
        self.data.want(wanted)
    }

    /// The receipt at `version` mints `minted`, each with its place, and writes the data of
    /// `written`.
    pub(super) fn apply(
        &mut self,
        version: u64,
        minted: Vec<(Vec<u8>, u32)>,
        written: &[Vec<u8>],
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        for (key, place) in minted {
            let dated = self.pending.take_if(&key, |leaf| *leaf > version)?;
            if dated.is_some() {
                report.mint_versions_corrected += 1;
                self.out
                    .push((Table::NfMint, key, first_seen_value(version, place)))?;
            }
        }
        for key in written {
            // A write at or after the leaf would contradict it: only a pending id written before
            // its leaf is moved back.
            if let Some(leaf) = self.data.take_if(key, |leaf| *leaf > version)? {
                report.data_versions_corrected += 1;
                self.moves.push(data_move(key, leaf, version))?;
            }
        }
        Ok(())
    }

    /// The ones still waiting keep their leaf's version.
    pub(super) fn finish(mut self, report: &mut SeedReport) -> Result<(), SeedFailure> {
        report.mint_versions_unverifiable += self.pending.len();
        report.data_versions_unverifiable += self.data.len();
        self.pending.clear()?;
        self.data.clear()?;
        self.out.flush()?;
        Ok(self.moves.flush()?)
    }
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
