//! The `tx_marker` rows of the transactions the index keeps the history of, from their receipts
//! and their raw transactions: the ones the follower would have written had it followed them.
//! Who owns each node, and what each vault holds, is read from the rows seeded before.
//!
//! Each thread takes stretches of versions and writes their rows itself, so memory does not
//! grow with how many versions are marked.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use radixd_index_store::{MARKERS_FROM, Store, Table, marker_key, u64_value};
use radixd_indexer::{all_markers, store_backed_ancestry};

use crate::chunked::Chunked;
use crate::node_db::{NodeDb, Receipts, thread_panicked};
use crate::rules::SeedError;
use crate::{SeedFailure, decode_stored};

/// Versions a thread takes at a time.
const STRETCH: u64 = 16_384;

/// Owners and vault resources each thread keeps in memory, of each kind.
const LINKS: usize = 100_000;

/// Threads of the marker pass at most: each takes some 60 MiB, and on mainnet two need half a
/// minute for the default window.
const MOST_THREADS: usize = 2;

/// What the marker pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MarkerSeed {
    /// The first version marked: every transaction from it to the tip has its rows.
    pub from: u64,
    /// Transactions with at least one marker.
    pub transactions: u64,
    /// Rows written.
    pub rows: u64,
}

/// Writes the markers of every transaction from `window` versions behind `tip` (`None`: from
/// genesis), or from the oldest the node still keeps, up to `tip`, in `threads` threads, at most
/// [`MOST_THREADS`]; and then [`MARKERS_FROM`]. Rows and mark a seed cut short left are removed first.
///
/// # Errors
/// The node's or the store's; [`SeedError::Receipt`] for a receipt that does not decode,
/// [`SeedError::Markers`] for one that names a node the seeded rows give no owner of.
pub fn seed_markers(
    node: &NodeDb,
    store: &Store,
    (tip, window): (u64, Option<u64>),
    threads: usize,
) -> Result<MarkerSeed, SeedFailure> {
    store.seed_delete(&[(Table::Checkpoint, MARKERS_FROM.to_vec())])?;
    store.seed_clear(Table::TxMarker, &[])?;
    let bottom = window.map_or(1, |w| tip.saturating_sub(w).max(1));
    let pass = Pass {
        receipts: node.receipts(),
        store,
        end: tip.saturating_add(1),
        taken: AtomicU64::new(0),
        from: AtomicU64::new(bottom),
        failed: AtomicBool::new(false),
    };
    let done: Vec<Result<(u64, u64), SeedFailure>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..marker_threads(threads))
            .map(|_| scope.spawn(|| pass.work()))
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap_or_else(|_| Err(thread_panicked())))
            .collect()
    });
    let mut out = MarkerSeed {
        from: pass.from.into_inner(),
        ..MarkerSeed::default()
    };
    for part in done {
        let (transactions, rows) = part?;
        out.transactions += transactions;
        out.rows += rows;
    }
    // The mark last: a seed cut short before it leaves no rows that look complete.
    store.seed(&[(
        Table::Checkpoint,
        MARKERS_FROM.to_vec(),
        u64_value(out.from),
    )])?;
    Ok(out)
}

/// How many of the `threads` offered the pass uses.
fn marker_threads(threads: usize) -> usize {
    threads.clamp(1, MOST_THREADS)
}

/// What the threads of a pass share.
struct Pass<'a> {
    receipts: Receipts<'a>,
    store: &'a Store,
    /// Past the newest version to mark.
    end: u64,
    /// Stretches handed out, newest first.
    taken: AtomicU64,
    /// The first version to mark: it rises to just above the newest one the node lacks.
    from: AtomicU64,
    /// A thread failed: the others stop.
    failed: AtomicBool,
}

impl Pass<'_> {
    /// One thread: stretches until none is left. Gives the transactions marked and their rows.
    fn work(&self) -> Result<(u64, u64), SeedFailure> {
        let done = self.stretches();
        if done.is_err() {
            self.failed.store(true, Ordering::Relaxed);
        }
        done
    }

    fn stretches(&self) -> Result<(u64, u64), SeedFailure> {
        let ancestry = store_backed_ancestry(self.store.clone().into(), LINKS);
        let mut out = Chunked::new(self.store);
        let (mut transactions, mut rows) = (0, 0);
        while !self.failed.load(Ordering::Relaxed) {
            let above = self.taken.fetch_add(1, Ordering::Relaxed) * STRETCH;
            let top = self.end.saturating_sub(above);
            let from = self.from.load(Ordering::Relaxed);
            if top <= from {
                break;
            }
            let bottom = top.saturating_sub(STRETCH).max(from);
            let mut raws = self.receipts.raw_back();
            // The lowest version read whole.
            let mut reached = top;
            self.receipts.back(top, |version, bytes| {
                let Some(raw) = raws.at(version)? else {
                    return Ok(true);
                };
                let receipt = decode_stored(version, bytes)?;
                let markers = all_markers(&raw, &receipt, &ancestry)
                    .map_err(|e| SeedError::Markers(version, e))?;
                transactions += u64::from(!markers.is_empty());
                rows += markers.len() as u64;
                for marker in markers {
                    out.push((Table::TxMarker, marker_key(marker, version), Vec::new()))?;
                }
                reached = version;
                Ok(version <= bottom)
            })?;
            if reached > bottom {
                self.from.fetch_max(reached, Ordering::Relaxed);
            }
        }
        out.flush()?;
        Ok((transactions, rows))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pass_uses_one_thread_or_two_whatever_it_is_offered() {
        assert_eq!([0, 1, 2, 8].map(super::marker_threads), [1, 1, 2, 2]);
    }
}
