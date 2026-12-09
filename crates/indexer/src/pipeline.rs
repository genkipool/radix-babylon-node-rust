//! Pages in, verified and indexed tables out: the stream verifier, the indexer and the store in
//! one step per page. Restarts re-verify from the last epoch start written and skip what the
//! tables already hold.

use std::sync::Arc;

use radix_common::prelude::*;
use radixd_index_store::{Applied, Batch, Store, StoreError, Table, vault_history_key};
use radixd_ingest::Ancestry;
use radixd_ledger_source::Transaction;
use radixd_ledger_types::{
    LedgerHashes, LedgerTransactionReceipt, RoundInfo, StreamVerifier, VerifyError, round_update,
};

use crate::{IndexError, store_backed_ancestry, stretch_batch};

const EPOCH_START: &[u8] = b"epoch_start";

/// The round the ledger stood in at `version` (the last round update at or before it), as
/// far back as the index has taken round updates: `None` before the first one.
///
/// # Errors
/// The store's, or a malformed row.
pub fn round_at(store: &Store, version: u64) -> Result<Option<RoundInfo>, PipelineError> {
    store
        .last_at_or_before(Table::Round, &version.to_be_bytes())
        .map_err(PipelineError::Store)?
        .map(|(_, row)| RoundInfo::from_bytes(&row).ok_or(PipelineError::BadCheckpoint))
        .transpose()
}

/// The round rows, at most `limit`, that a window of `window` versions behind `cursor` no
/// longer needs: all those before the last one at or before `cursor - window`, which still
/// gives the round of every version from there on. None without a window.
///
/// # Errors
/// The store's.
fn rounds_to_prune(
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

/// The `vault_history` rows a window of `window` versions behind `cursor` no longer needs,
/// with the `history_by_version` entries that led to them (at most `limit` entries, oldest
/// first): for each vault written before `cursor - window`, every row before its last one at or
/// before that floor, which still gives its balance at every version from there on (a seed's
/// rows included). None without a window.
///
/// # Errors
/// The store's.
fn history_to_prune(
    store: &Store,
    window: Option<u64>,
    cursor: u64,
    limit: usize,
) -> Result<Vec<(Table, Vec<u8>)>, PipelineError> {
    let Some(floor) = window.and_then(|w| cursor.checked_sub(w)) else {
        return Ok(Vec::new());
    };
    let store_err = PipelineError::Store;
    let mut out = Vec::new();
    let mut done = std::collections::HashSet::new();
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

/// The first version whose round the index knows (its first round update), `None` before any.
///
/// # Errors
/// The store's, or a malformed row.
pub fn rounds_known_from(store: &Store) -> Result<Option<u64>, PipelineError> {
    store
        .first_at_or_after(Table::Round, &0u64.to_be_bytes())
        .map_err(PipelineError::Store)?
        .map(|(key, _)| {
            key.as_slice()
                .try_into()
                .map(u64::from_be_bytes)
                .map_err(|_| PipelineError::BadCheckpoint)
        })
        .transpose()
}

/// The round the index stands in: the round at its cursor.
///
/// # Errors
/// The store's, or a malformed row.
pub fn ledger_round(store: &Store) -> Result<Option<RoundInfo>, PipelineError> {
    match store.cursor().map_err(PipelineError::Store)? {
        Some(cursor) => round_at(store, cursor),
        None => Ok(None),
    }
}

fn round_row(version: u64, round: &RoundInfo) -> (Vec<u8>, Vec<u8>) {
    (version.to_be_bytes().to_vec(), round.to_bytes().to_vec())
}

/// Why a page could not be taken. After any of them, drop the pipeline and open it again.
#[derive(Debug)]
pub enum PipelineError {
    Verify(VerifyError),
    Index(IndexError),
    Store(StoreError),
    /// The checkpoint row is not a version and three roots.
    BadCheckpoint,
    /// A `history_by_version` key that is not a version and a vault.
    BadHistoryEntry,
}

/// What one page did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fed {
    /// Transactions verified (all of the page).
    pub verified: usize,
    /// Of them, transactions newly written (the rest were already in the tables).
    pub written: usize,
}

/// The stream verifier, the ancestry and the store, moved together page by page.
#[derive(Debug)]
pub struct Pipeline {
    store: Arc<Store>,
    verifier: StreamVerifier,
    ancestry: Ancestry,
    round_window: Option<u64>,
}

/// Versions behind the cursor whose round the index keeps by default (a few days of Stokenet,
/// where every version can be a round update): older `at_ledger_state` reads are refused.
pub const DEFAULT_ROUND_WINDOW: u64 = 1_000_000;

/// Round rows deleted at most per page, so a first prune of a long table spreads over pages.
const ROUND_PRUNE_PER_PAGE: usize = 10_000;

fn encode_checkpoint(version: u64, roots: &LedgerHashes) -> Vec<u8> {
    [
        &version.to_be_bytes()[..],
        &roots.state_root.0,
        &roots.transaction_root.0,
        &roots.receipt_root.0,
    ]
    .concat()
}

fn decode_checkpoint(row: &[u8]) -> Option<(u64, LedgerHashes)> {
    let (version, roots) = row.split_first_chunk::<8>()?;
    let hash = |i: usize| {
        roots
            .get(i * 32..(i + 1) * 32)
            .and_then(|b| b.try_into().ok())
            .map(Hash)
    };
    if roots.len() != 96 {
        return None;
    }
    Some((
        u64::from_be_bytes(*version),
        LedgerHashes {
            state_root: hash(0)?,
            transaction_root: hash(1)?,
            receipt_root: hash(2)?,
        },
    ))
}

/// The batch that ends a seed taken from a state snapshot at `version`: the cursor moves to
/// `version`, and stream verification restarts at the epoch start `epoch_start`, whose roots are
/// `roots` (the transactions after it up to `version` are then verified again, not re-indexed).
/// `None` when `epoch_start` is after `version`.
/// `round` is the last round update at or before `version`, taken at `round_version`.
#[must_use]
pub fn seed_end(
    version: u64,
    epoch_start: u64,
    roots: &LedgerHashes,
    (round_version, round): (u64, &RoundInfo),
) -> Option<Batch> {
    if round_version > version {
        return None;
    }
    if epoch_start > version {
        return None;
    }
    let mut batch = Batch::new(version, version);
    batch.put(
        Table::Checkpoint,
        EPOCH_START.to_vec(),
        encode_checkpoint(epoch_start, roots),
    );
    let (key, value) = round_row(round_version, round);
    batch.put(Table::Round, key, value);
    Some(batch)
}

impl Pipeline {
    /// Opens on `store`: verification starts at the last epoch start written (or before genesis),
    /// and the ancestry reads the tables through a cache of `cache` links per kind.
    ///
    /// # Errors
    /// The store's, or a malformed checkpoint.
    pub fn resume(store: Arc<Store>, cache: usize) -> Result<Self, PipelineError> {
        let verifier = match store
            .lookup(Table::Checkpoint, EPOCH_START)
            .map_err(PipelineError::Store)?
        {
            None => StreamVerifier::from_pre_genesis(),
            Some(row) => {
                let (version, roots) =
                    decode_checkpoint(&row).ok_or(PipelineError::BadCheckpoint)?;
                StreamVerifier::at_epoch_start(version, roots)
            }
        };
        let ancestry = store_backed_ancestry(store.clone(), cache);
        Ok(Self {
            store,
            verifier,
            ancestry,
            round_window: Some(DEFAULT_ROUND_WINDOW),
        })
    }

    /// Keeps the rounds of the last `window` versions behind the cursor (`None`: all of them).
    #[must_use]
    pub const fn with_round_window(mut self, window: Option<u64>) -> Self {
        self.round_window = window;
        self
    }

    /// Deletes into `batch` the round rows no longer needed once the cursor is at `cursor`.
    fn prune_rounds(&self, batch: &mut Batch, cursor: u64) -> Result<(), PipelineError> {
        for key in rounds_to_prune(&self.store, self.round_window, cursor, ROUND_PRUNE_PER_PAGE)? {
            batch.delete(Table::Round, key);
        }
        for (table, key) in
            history_to_prune(&self.store, self.round_window, cursor, ROUND_PRUNE_PER_PAGE)?
        {
            batch.delete(table, key);
        }
        Ok(())
    }

    /// The first version the next page must start at.
    #[must_use]
    pub const fn wanted_from(&self) -> u64 {
        self.verifier.verified_up_to().0.saturating_add(1)
    }

    /// Verifies a page's transactions in order, indexes those the tables do not hold yet and
    /// commits them with the cursor (and, if an epoch ended in them, the new checkpoint).
    ///
    /// # Errors
    /// Any of [`PipelineError`]; the pipeline must then be reopened.
    pub fn take_page(&mut self, page: &[Transaction]) -> Result<Fed, PipelineError> {
        let cursor = self
            .store
            .cursor()
            .map_err(PipelineError::Store)?
            .unwrap_or(0);
        let mut fresh: Vec<(u64, LedgerTransactionReceipt)> = Vec::new();
        let mut epoch_start = None;
        let mut rounds = Vec::new();
        for t in page {
            let v = self
                .verifier
                .accept_next(t.state_version, &t.raw, &t.receipt, &t.identifiers)
                .map_err(PipelineError::Verify)?;
            if v.state_version <= cursor {
                continue;
            }
            if v.epoch_change {
                epoch_start = Some((v.state_version, v.identifiers.resultant_ledger_hashes));
            }
            if let Some(r) = round_update(&t.raw) {
                rounds.push(round_row(t.state_version, &r));
            }
            fresh.push((v.state_version, v.receipt));
        }
        let written = fresh.len();
        if fresh.is_empty() {
            return Ok(Fed {
                verified: page.len(),
                written,
            });
        }
        let mut batch: Batch = stretch_batch(&fresh, &mut self.ancestry, Some(&self.store))
            .map_err(|e| {
                self.ancestry.discard();
                PipelineError::Index(e)
            })?;
        if let Some((version, roots)) = epoch_start {
            batch.put(
                Table::Checkpoint,
                EPOCH_START.to_vec(),
                encode_checkpoint(version, &roots),
            );
        }
        for (key, value) in rounds {
            batch.put(Table::Round, key, value);
        }
        if let Some(&(last, _)) = fresh.last() {
            self.prune_rounds(&mut batch, last)?;
        }
        match self.store.commit(&batch) {
            Ok(Applied::Written | Applied::AlreadyApplied) => self.ancestry.committed(),
            Err(e) => {
                self.ancestry.discard();
                return Err(PipelineError::Store(e));
            }
        }
        Ok(Fed {
            verified: page.len(),
            written,
        })
    }

    /// Links held in memory by the ancestry: (not yet committed, cached).
    #[must_use]
    pub fn links_in_memory(&self) -> (usize, usize) {
        self.ancestry.held()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoints_round_trip_and_bad_rows_are_refused() {
        let roots = LedgerHashes {
            state_root: Hash([1; 32]),
            transaction_root: Hash([2; 32]),
            receipt_root: Hash([3; 32]),
        };
        let row = encode_checkpoint(42, &roots);
        assert_eq!(decode_checkpoint(&row), Some((42, roots)));
        assert_eq!(decode_checkpoint(&row[..row.len() - 1]), None);
        assert_eq!(decode_checkpoint(&[row.clone(), vec![0]].concat()), None);
    }
}

#[cfg(test)]
#[path = "pipeline_tests.rs"]
mod round_window_tests;
