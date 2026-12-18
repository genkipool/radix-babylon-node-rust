//! The kept window: what the index deletes once the cursor has moved `window` versions past it.
//!
//! Rounds go first: the last round update at or before `cursor - window` stays, so every version
//! from there on still has its ledger state, and the first round row left is the first version a
//! read may ask for. The history tables are then cut at a floor that is never past that first
//! readable version (nor past `cursor - window`), so a read allowed at any version still finds the
//! row it found before:
//! - `vault_history`: through `history_by_version`, each vault keeps its last row at or before
//!   the floor.
//! - `kv_entry`, `metadata_entry`, `nf_data`, `resource_supply` (versioned rows, one run per
//!   entry, versions ascending): a row goes when a later row of the same entry is at or before
//!   the floor.
//! - `entity_tx`: a row before the floor goes (a read at a version only looks at the rows after
//!   it).
//! - `tx_fee`: a row before the floor goes.
//!
//! The versioned tables and `entity_tx` are keyed by entity first, so their old rows cannot be
//! found by version: a sweep walks them in bounded pieces, a few per page, round and round.

use std::collections::HashSet;

use radixd_index_store::{Store, Table, vault_history_key};

use crate::PipelineError;
use crate::pipeline::rounds_known_from;

/// The table the sweep walks after `table`, round and round.
const fn swept_after(table: Table) -> Table {
    match table {
        Table::EntityTx => Table::KvEntry,
        Table::KvEntry => Table::MetadataEntry,
        Table::MetadataEntry => Table::NfData,
        Table::NfData => Table::ResourceSupply,
        _ => Table::EntityTx,
    }
}

/// How many tables the sweep walks.
const SWEPT: usize = 5;

/// The round rows, at most `limit`, that a window of `window` versions behind `cursor` no
/// longer needs: all those before the last one at or before `cursor - window`, which still
/// gives the round of every version from there on. None without a window.
///
/// # Errors
/// The store's.
pub(crate) fn rounds_to_prune(
    store: &Store,
    window: Option<u64>,
    cursor: u64,
    limit: usize,
) -> Result<Vec<Vec<u8>>, PipelineError> {
    let Some(floor) = window.and_then(|w| cursor.checked_sub(w)) else {
        return Ok(Vec::new());
    };
    let Some((keep, _)) = store
        .last_at_or_before(Table::Round, &floor.to_be_bytes())
        .map_err(PipelineError::Store)?
    else {
        return Ok(Vec::new());
    };
    store
        .keys_before(Table::Round, &keep, limit)
        .map_err(PipelineError::Store)
}

/// Where the history tables may be cut while the cursor is at `cursor`: `cursor - window`, but
/// never past the first version a read may still ask for (the first round row). None without a
/// window, before the cursor is a window past genesis, or before any round.
///
/// # Errors
/// The store's, or a malformed round row.
pub(crate) fn history_floor(
    store: &Store,
    window: Option<u64>,
    cursor: u64,
) -> Result<Option<u64>, PipelineError> {
    let Some(floor) = window.and_then(|w| cursor.checked_sub(w)) else {
        return Ok(None);
    };
    Ok(rounds_known_from(store)?.map(|readable| readable.min(floor)))
}

/// The `vault_history` rows a cut at `floor` no longer needs, with the `history_by_version`
/// entries that led to them (at most `limit` entries, oldest first): for each vault written
/// before `floor`, every row before its last one at or before it, which still gives its balance
/// at every version from there on (a seed's rows included).
///
/// # Errors
/// The store's.
pub(crate) fn history_to_prune(
    store: &Store,
    floor: u64,
    limit: usize,
) -> Result<Vec<(Table, Vec<u8>)>, PipelineError> {
    let store_err = PipelineError::Store;
    let mut out = Vec::new();
    let mut done = HashSet::new();
    for entry in store
        .keys_before(Table::HistoryByVersion, &floor.to_be_bytes(), limit)
        .map_err(store_err)?
    {
        let vault = entry
            .get(8..)
            .filter(|v| v.len() == 30)
            .ok_or(PipelineError::BadHistoryEntry)?
            .to_vec();
        out.push((Table::HistoryByVersion, entry));
        if !done.insert(vault.clone()) {
            continue;
        }
        let Some((kept, _)) = store
            .last_at_or_before(Table::VaultHistory, &vault_history_key(&vault, floor))
            .map_err(store_err)?
            .filter(|(k, _)| k.starts_with(&vault))
        else {
            continue;
        };
        for key in store
            .keys_between(
                Table::VaultHistory,
                &vault_history_key(&vault, 0),
                &kept,
                usize::MAX,
            )
            .map_err(store_err)?
        {
            out.push((Table::VaultHistory, key));
        }
    }
    Ok(out)
}

/// The `tx_fee` rows before `floor`, at most `limit`, oldest first.
///
/// # Errors
/// The store's.
pub(crate) fn fees_to_prune(
    store: &Store,
    floor: u64,
    limit: usize,
) -> Result<Vec<Vec<u8>>, PipelineError> {
    store
        .keys_before(Table::TxFee, &floor.to_be_bytes(), limit)
        .map_err(PipelineError::Store)
}

/// A key's entry (all but its last 8 bytes) and state version (those 8, big-endian).
fn split_version(key: &[u8]) -> Option<(&[u8], u64)> {
    let (entry, version) = key.split_last_chunk::<8>()?;
    Some((entry, u64::from_be_bytes(*version)))
}

/// Where the sweep stands: the table it is in and the key it goes on from (inclusive, so a run
/// of one entry split between two pieces is still seen whole).
#[derive(Debug)]
pub(crate) struct Sweep {
    table: Table,
    from: Vec<u8>,
}

impl Default for Sweep {
    fn default() -> Self {
        Self {
            table: Table::EntityTx,
            from: Vec::new(),
        }
    }
}

impl Sweep {
    /// The swept rows a cut at `floor` no longer needs, reading at most `limit` keys; it goes on
    /// from where this call stopped.
    ///
    /// # Errors
    /// The store's, or a key too short to hold a state version.
    pub(crate) fn next(
        &mut self,
        store: &Store,
        floor: u64,
        limit: usize,
    ) -> Result<Vec<(Table, Vec<u8>)>, PipelineError> {
        let mut budget = limit;
        let mut out = Vec::new();
        // Each table at most once a call, so a whole short pass ends here.
        for _ in 0..SWEPT {
            let table = self.table;
            let keys = store
                .keys_from(table, &self.from, budget)
                .map_err(PipelineError::Store)?;
            for (i, key) in keys.iter().enumerate() {
                let (entry, version) = split_version(key).ok_or(PipelineError::BadSweptKey)?;
                let stale = if table == Table::EntityTx {
                    version < floor
                } else {
                    let next = keys.get(i + 1).map(|k| split_version(k));
                    let next = next
                        .map(|n| n.ok_or(PipelineError::BadSweptKey))
                        .transpose()?;
                    next.is_some_and(|(e, v)| e == entry && v <= floor)
                };
                if stale {
                    out.push((table, key.clone()));
                }
            }
            if keys.len() >= budget {
                // Budget spent: go on from the last key read, whose successor is still unseen
                // (a limit of 1 then reads it alone; the next call, with more, moves on).
                if let Some(last) = keys.last() {
                    self.from.clone_from(last);
                }
                break;
            }
            // The table's end: the next one, from its start.
            budget -= keys.len();
            self.table = swept_after(table);
            self.from.clear();
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "prune_tests.rs"]
mod tests;
