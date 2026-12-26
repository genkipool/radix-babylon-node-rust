//! Pages in, verified and indexed tables out: the stream verifier, the indexer and the store in
//! one step per page. Restarts re-verify from the last epoch start written and skip what the
//! tables already hold.

use std::sync::Arc;

use radix_common::prelude::*;
use radixd_index_store::{
    Applied, Batch, IMPLICIT_FROM_GENESIS, MARKERS_FROM, ROUNDS_FROM, Rows, SEEDED_AT, Store,
    StoreError, Table, decode_version_key, marker_key, u64_value,
};
use radixd_ingest::Ancestry;
use radixd_ledger_source::Transaction;
use radixd_ledger_types::{
    LedgerHashes, LedgerTransactionReceipt, RoundInfo, StreamVerifier, VerifyError, round_update,
    transaction_kind,
};

use crate::implicit::Implicit;
use crate::markers::sender_markers;
use crate::marks;
use crate::prune::{Cuts, fees_to_prune, history_floor, history_to_prune, rounds_to_prune};
use crate::rounds::{markers_from, round_row};
use crate::subintents::finalized_subintents;
use crate::sweep::Sweep;
use crate::{IndexError, store_backed_ancestry, stretch_batch};

const EPOCH_START: &[u8] = b"epoch_start";

/// Why a page could not be taken. After any of them, drop the pipeline and open it again.
#[derive(Debug)]
pub enum PipelineError {
    /// A transaction that is not what the ledger signed.
    Verify(VerifyError),
    /// A transaction that cannot be indexed.
    Index(IndexError),
    /// The store refused the page or failed.
    Store(StoreError),
    /// A checkpoint row is not a version and three roots, or not the version of a seed.
    BadCheckpoint,
    /// A `history_by_version` key that is not a version and a vault.
    BadHistoryEntry,
    /// A key of a swept history table too short to end in a state version.
    BadSweptKey,
}

/// The store's words as they are; the rest by their names.
impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(e) => write!(f, "{e}"),
            other => write!(f, "{other:?}"),
        }
    }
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
    sweep: Sweep,
    cuts: Cuts,
}

/// Versions behind the cursor whose history the index keeps by default: about 30 days of mainnet,
/// as much as a node that prunes always keeps. Older `at_ledger_state` reads are refused.
pub const DEFAULT_ROUND_WINDOW: u64 = 8_000_000;

/// Rows of each kind deleted (or, for the sweep, keys read) at most per page, so a first prune of
/// a long table spreads over pages.
const PRUNE_PER_PAGE: usize = 10_000;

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
/// `round` is the last round update at or before `version`, taken at `round_version`; the versions
/// from there to `version` stay unreadable (`seeded_at` row).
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
    batch.put(Table::Checkpoint, SEEDED_AT.to_vec(), u64_value(version));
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
            sweep: Sweep::default(),
            cuts: Cuts::default(),
        })
    }

    /// Keeps the rounds and histories of the last `window` versions behind the cursor (`None`:
    /// all of them). The pruning itself is in this crate's `prune` module.
    #[must_use]
    pub const fn with_round_window(mut self, window: Option<u64>) -> Self {
        self.round_window = window;
        self
    }

    /// The failure of a stretch that is not written: what the ancestry learned of it goes too.
    fn unlearn(&mut self, e: IndexError) -> PipelineError {
        self.ancestry.discard();
        PipelineError::Index(e)
    }

    /// Deletes into `batch` what the kept window no longer needs once the cursor is at
    /// `cursor` (see [`crate::prune`]), a bounded piece of each kind per page.
    pub(crate) fn prune_window(
        &mut self,
        batch: &mut Batch,
        cursor: u64,
    ) -> Result<(), PipelineError> {
        let window = self.round_window;
        let rounds = rounds_to_prune(&self.store, &mut self.cuts, window, cursor, PRUNE_PER_PAGE)?;
        if let Some(last) = rounds.last() {
            let last = decode_version_key(last).ok_or(PipelineError::BadCheckpoint)?;
            let from = u64_value(last.saturating_add(1));
            batch.put(Table::Checkpoint, ROUNDS_FROM.to_vec(), from);
        }
        for key in rounds {
            batch.delete(Table::Round, key);
        }
        let Some(floor) = history_floor(&self.store, &self.cuts, window, cursor)? else {
            return Ok(());
        };
        for (table, key) in history_to_prune(&self.store, &mut self.cuts, floor, PRUNE_PER_PAGE)? {
            batch.delete(table, key);
        }
        for key in fees_to_prune(&self.store, &mut self.cuts, floor, PRUNE_PER_PAGE)? {
            batch.delete(Table::TxFee, key);
        }
        for (table, key) in self.sweep.next(&self.store, floor, PRUNE_PER_PAGE)? {
            batch.delete(table, key);
        }
        // From now on markers before the floor go, some sooner than others.
        if markers_from(&*self.store)? < floor {
            batch.put(Table::Checkpoint, MARKERS_FROM.to_vec(), u64_value(floor));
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
        let mut subintents = Vec::new();
        let mut markers = Vec::new();
        let mut implicit = None;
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
            subintents.extend(finalized_subintents(&v));
            let kind = transaction_kind(&t.raw);
            let of_transaction = sender_markers(kind.as_ref(), &v.receipt.outcome).into_iter();
            markers.extend(of_transaction.map(|marker| marker_key(marker, v.state_version)));
            if fresh.is_empty()
                && marks::holds(&self.store, v.state_version, IMPLICIT_FROM_GENESIS)
                    .map_err(PipelineError::Index)?
            {
                implicit = Some(Implicit::default());
            }
            if let Some(implicit) = &mut implicit {
                implicit
                    .learn(&v, kind.as_ref())
                    .map_err(PipelineError::Index)?;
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
        let mut batch: Batch =
            stretch_batch(&fresh, &mut self.ancestry, &self.store).map_err(|e| self.unlearn(e))?;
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
        for (key, value) in subintents {
            batch.put(Table::Subintent, key, value);
        }
        if let (Some(implicit), Some(&(first, _))) = (implicit, fresh.first()) {
            let written = implicit.write(&mut batch, &self.store, first);
            written.map_err(|e| self.unlearn(e))?;
        }
        for key in markers {
            batch.put(Table::TxMarker, key, Vec::new());
        }
        if let Some(&(last, _)) = fresh.last() {
            self.prune_window(&mut batch, last)?;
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

    /// The number itself: it decides the oldest `at_ledger_state` answered and what is pruned.
    #[test]
    fn a_pipeline_keeps_eight_million_versions_unless_told_otherwise() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path(), true).unwrap());
        let pipeline = Pipeline::resume(store, 1).unwrap();
        assert_eq!(pipeline.round_window, Some(8_000_000));
    }

    #[test]
    fn a_failure_of_the_store_is_told_in_its_words() {
        let store = StoreError::AlreadyFollowing { cursor: 7 };
        let words = store.to_string();
        assert_eq!(PipelineError::Store(store).to_string(), words);
        assert_eq!(PipelineError::BadCheckpoint.to_string(), "BadCheckpoint");
    }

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

    #[test]
    fn a_seed_ends_at_or_after_its_epoch_start_and_its_round() {
        let roots = LedgerHashes {
            state_root: Hash([1; 32]),
            transaction_root: Hash([2; 32]),
            receipt_root: Hash([3; 32]),
        };
        let round = RoundInfo {
            epoch: 4,
            round: 2,
            proposer_timestamp_ms: 7,
        };
        let end = |epoch_start, round_at| seed_end(10, epoch_start, &roots, (round_at, &round));
        assert!(end(11, 9).is_none());
        assert!(end(9, 11).is_none());
        assert!(end(10, 10).is_some());

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        assert_eq!(crate::ledger_round(&store).unwrap(), None);
        store.commit(&end(8, 9).unwrap()).unwrap();
        assert_eq!(crate::ledger_round(&store).unwrap(), Some(round));
    }
}
