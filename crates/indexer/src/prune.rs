//! The kept window: what the index deletes once the cursor has moved `window` versions past it.
//!
//! Rounds go first: the last round update at or before `cursor - window` stays, so every version
//! from there on still has its ledger state, and the first round row left is the first version a
//! read may ask for. The history tables are then cut at a floor that is never past that first
//! readable version (nor past `cursor - window`), so a read allowed at any version still finds the
//! row it found before:
//! - `vault_history`: through `history_by_version`, each vault keeps its last row at or before
//!   the floor.
//! - the versioned tables (one run of rows per entry, versions ascending: `kv_entry`,
//!   `substate`, the counts and the rest [`crate::sweep::how_kept`] names): a row goes when a later row of the same
//!   entry is at or before the floor.
//! - `entity_tx`: a row before the floor goes (a read at a version only looks at the rows after
//!   it).
//! - `tx_fee`: a row before the floor goes.
//!
//! The versioned tables and `entity_tx` are keyed by entity first, so their old rows cannot be
//! found by version: a sweep walks them in bounded pieces, a few per page, round and round.

use std::collections::HashSet;

use radixd_index_store::{
    Rows, Store, Table, decode_history_by_version_key, version_key, versioned_key,
};

use crate::PipelineError;
use crate::pipeline::first_round_from;

/// Where the last piece cut from the start of each table cut by version began. Until RocksDB
/// compacts them, deleted rows stay as marks a read from the table's start walks one by one:
/// after a long prune that was most of a page's time. The next piece is looked for from here,
/// not from past what was cut, so a piece whose page was not written is found again.
#[derive(Debug, Default)]
pub(crate) struct Cuts {
    rounds: Vec<u8>,
    history: Vec<u8>,
    fees: Vec<u8>,
}

/// A table's first keys below `before`, at most `limit`, looked for from `start`, which moves to
/// the first one found.
fn first_keys(
    store: &Store,
    (table, start): (Table, &mut Vec<u8>),
    before: &[u8],
    limit: usize,
) -> Result<Vec<Vec<u8>>, PipelineError> {
    let keys = store
        .keys_between(table, start, before, limit)
        .map_err(PipelineError::Store)?;
    if let Some(first) = keys.first() {
        start.clone_from(first);
    }
    Ok(keys)
}

/// The round rows, at most `limit`, that a window of `window` versions behind `cursor` no
/// longer needs: all those before the last one at or before `cursor - window`, which still
/// gives the round of every version from there on. None without a window.
///
/// # Errors
/// The store's.
pub(crate) fn rounds_to_prune(
    store: &Store,
    cuts: &mut Cuts,
    window: Option<u64>,
    cursor: u64,
    limit: usize,
) -> Result<Vec<Vec<u8>>, PipelineError> {
    let Some(floor) = window.and_then(|w| cursor.checked_sub(w)) else {
        return Ok(Vec::new());
    };
    let Some((keep, _)) = store
        .last_at_or_before(Table::Round, &version_key(floor))
        .map_err(PipelineError::Store)?
    else {
        return Ok(Vec::new());
    };
    first_keys(store, (Table::Round, &mut cuts.rounds), &keep, limit)
}

/// Where the history tables may be cut while the cursor is at `cursor`: `cursor - window`, but
/// never past the first version a read may still ask for (the first round row). None without a
/// window, before the cursor is a window past genesis, or before any round.
///
/// # Errors
/// The store's, or a malformed round row.
pub(crate) fn history_floor(
    store: &Store,
    cuts: &Cuts,
    window: Option<u64>,
    cursor: u64,
) -> Result<Option<u64>, PipelineError> {
    let Some(floor) = window.and_then(|w| cursor.checked_sub(w)) else {
        return Ok(None);
    };
    let first = first_round_from(store, &cuts.rounds)?;
    Ok(first.map(|(readable, _)| readable.min(floor)))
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
    cuts: &mut Cuts,
    floor: u64,
    limit: usize,
) -> Result<Vec<(Table, Vec<u8>)>, PipelineError> {
    let store_err = PipelineError::Store;
    let mut out = Vec::new();
    let mut done = HashSet::new();
    let entries = (Table::HistoryByVersion, &mut cuts.history);
    for entry in first_keys(store, entries, &version_key(floor), limit)? {
        let (_, vault) =
            decode_history_by_version_key(&entry).ok_or(PipelineError::BadHistoryEntry)?;
        out.push((Table::HistoryByVersion, entry));
        if !done.insert(vault) {
            continue;
        }
        let Some((kept, _)) = store
            .last_versioned(Table::VaultHistory, &vault, floor)
            .map_err(store_err)?
        else {
            continue;
        };
        for key in store
            .keys_between(
                Table::VaultHistory,
                &versioned_key(&vault, 0),
                &versioned_key(&vault, kept),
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
    cuts: &mut Cuts,
    floor: u64,
    limit: usize,
) -> Result<Vec<Vec<u8>>, PipelineError> {
    let fees = (Table::TxFee, &mut cuts.fees);
    first_keys(store, fees, &version_key(floor), limit)
}

#[cfg(test)]
#[path = "prune_tests.rs"]
mod tests;
