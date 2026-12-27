//! Backward scans over the stored receipts, on one thread or several.

use super::*;

impl<'a> Receipts<'a> {
    /// The stored raw transactions, for a scan that goes back through them beside the receipts.
    #[must_use]
    pub const fn raw_back(&self) -> RawBack<'a> {
        RawBack {
            db: self.db,
            iter: None,
        }
    }

    /// Calls `f` on the stored receipts below `below`, newest first and one after another, until
    /// `f` returns `Ok(true)` or a version is missing (pruned): one reverse scan, not a lookup
    /// per version, and without filling the block cache.
    ///
    /// # Errors
    /// RocksDB's, a key that is not a version, or the first error `f` returns.
    pub fn back(
        &self,
        below: u64,
        mut f: impl FnMut(u64, &[u8]) -> Result<bool, SeedFailure>,
    ) -> Result<(), SeedFailure> {
        if below == 0 {
            return Ok(());
        }
        let mut read = ReadOptions::default();
        read.fill_cache(false);
        read.set_readahead_size(READAHEAD);
        let from = (below - 1).to_be_bytes();
        let family = open_family(self.db, RECEIPTS)?;
        let iter = self.db.iterator_cf_opt(
            family,
            read,
            IteratorMode::From(&from, rocksdb::Direction::Reverse),
        );
        let mut expected = below - 1;
        for item in iter {
            let (key, value) = item?;
            let bytes: [u8; 8] = key
                .as_ref()
                .try_into()
                .map_err(|_| SeedFailure::NodeLayout("a receipt key is not 8 bytes".into()))?;
            if u64::from_be_bytes(bytes) != expected || f(expected, &value)? || expected == 0 {
                break;
            }
            expected -= 1;
        }
        Ok(())
    }

    /// Reads at most `count` stored receipts below `below`, newest first, as [`Receipts::back`]
    /// does, but `threads` at a time: each window of versions is split into one contiguous
    /// range per thread, each runs what `map` makes on every receipt of its range, and `sink` then gets what
    /// that gave, newest first, in this thread. Stops, as the one-thread scan would, where
    /// `sink` returns `Ok(true)`, at the first missing (pruned) version or at the newest error.
    /// Gives how many receipts the one-thread scan would have read (below `below` down to the
    /// last one handed on).
    ///
    /// A thread holds a bounded number of results: where nearly every receipt gives one, the
    /// scan goes on from where the newest full thread stopped, with ranges that cannot fill.
    ///
    /// # Errors
    /// RocksDB's, a key that is not a version, or the newest error of `map` or `sink`.
    pub fn back_parallel<T: Send, M>(
        &self,
        below: u64,
        count: u64,
        threads: usize,
        map: impl Fn() -> M + Sync,
        sink: impl FnMut(u64, T) -> Result<bool, SeedFailure>,
    ) -> Result<u64, SeedFailure>
    where
        M: FnMut(u64, &[u8]) -> Result<Option<T>, SeedFailure>,
    {
        self.back_in_slices(
            below,
            count,
            (threads, PARALLEL_SLICE, MOST_HELD),
            map,
            sink,
        )
    }

    /// [`Receipts::back_parallel`] with its `(threads, versions of a range, results held)`.
    pub(super) fn back_in_slices<T: Send, M>(
        &self,
        below: u64,
        count: u64,
        (threads, longest, most): (usize, u64, usize),
        map: impl Fn() -> M + Sync,
        mut sink: impl FnMut(u64, T) -> Result<bool, SeedFailure>,
    ) -> Result<u64, SeedFailure>
    where
        M: FnMut(u64, &[u8]) -> Result<Option<T>, SeedFailure>,
    {
        let threads = threads.max(1) as u64;
        let bottom = below.saturating_sub(count);
        // A range of no more versions than results may be held never fills.
        let short = longest.min(most.max(1) as u64);
        let mut length = longest;
        let mut high = below;
        'windows: while high > bottom {
            let window = (threads * length).min(high - bottom);
            let low = high - window;
            let slice = window.div_ceil(threads);
            // Newest first: thread i reads `from..to`, just below thread i - 1's range.
            let ranges: Vec<(u64, u64)> = (0..threads)
                .map(|i| high - (i * slice).min(window))
                .filter(|&to| to > low)
                .map(|to| (to.saturating_sub(slice).max(low), to))
                .collect();
            let map = &map;
            let results: Vec<Slice<T>> = std::thread::scope(|scope| {
                let workers: Vec<_> = ranges
                    .iter()
                    .map(|&(from, to)| {
                        scope.spawn(move || self.read_slice((from, to), most, map()))
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|w| {
                        w.join().unwrap_or_else(|_| Slice {
                            items: Vec::new(),
                            read: 0,
                            reached: false,
                            full: false,
                            failure: Some(thread_panicked()),
                        })
                    })
                    .collect()
            });
            let held = results.iter().map(|slice| slice.items.len()).max();
            // Newest range first, each newest first: the order the one-thread scan sees.
            for (&(_, to), slice) in ranges.iter().zip(results) {
                for (version, item) in slice.items {
                    if sink(version, item)? {
                        return Ok(below - version);
                    }
                }
                if let Some(failure) = slice.failure {
                    return Err(failure);
                }
                if slice.full {
                    high = to - slice.read;
                    length = short;
                    continue 'windows;
                }
                if !slice.reached {
                    // A missing version: the one-thread scan read down to just above it.
                    return Ok(below - (to - slice.read));
                }
            }
            high = low;
            // Long ranges again once one as dense as these would not fill.
            if (held.unwrap_or(0) as u64).saturating_mul(longest) < short.saturating_mul(slice) {
                length = longest;
            }
        }
        Ok(below - bottom)
    }

    /// One thread's part of [`Receipts::back_parallel`]: the receipts in `from..to`, newest
    /// first, until a missing version, `map`'s first error or `most` results.
    fn read_slice<T>(
        &self,
        (from, to): (u64, u64),
        most: usize,
        mut map: impl FnMut(u64, &[u8]) -> Result<Option<T>, SeedFailure>,
    ) -> Slice<T> {
        let mut out = Slice {
            items: Vec::new(),
            read: 0,
            reached: false,
            full: false,
            failure: None,
        };
        let scanned = self.back(to, |version, bytes| {
            out.read += 1;
            if let Some(item) = map(version, bytes)? {
                out.items.push((version, item));
            }
            out.reached = version <= from;
            out.full = !out.reached && out.items.len() >= most;
            Ok(out.reached || out.full)
        });
        if let Err(failure) = scanned {
            out.failure = Some(failure);
            out.reached = false;
        }
        out
    }
}

/// What a scan whose thread panicked fails with.
pub(crate) fn thread_panicked() -> SeedFailure {
    SeedFailure::NodeLayout("a receipt-scan thread panicked".into())
}

/// The stored raw transactions read backwards, one reverse scan while the versions asked for
/// follow one another down (from [`Receipts::raw_back`]).
pub struct RawBack<'a> {
    db: &'a DB,
    /// The scan, and the version it is ready for. What it holds next is at or below that one: a
    /// version the node lacks takes nothing from it.
    iter: Option<(std::iter::Peekable<rocksdb::DBIterator<'a>>, u64)>,
}

impl std::fmt::Debug for RawBack<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let next = self.iter.as_ref().map(|(_, next)| next);
        f.debug_struct("RawBack")
            .field("next", &next)
            .finish_non_exhaustive()
    }
}

impl RawBack<'_> {
    /// The raw transaction of `version`; `None` when the node no longer keeps it.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn at(&mut self, version: u64) -> Result<Option<Box<[u8]>>, SeedFailure> {
        let ready = self.iter.take().filter(|(_, next)| *next == version);
        let mut iter = if let Some((iter, _)) = ready {
            iter
        } else {
            let family = open_family(self.db, RAW_TRANSACTIONS)?;
            let mut read = ReadOptions::default();
            read.fill_cache(false);
            read.set_readahead_size(READAHEAD);
            let from = version.to_be_bytes();
            let mode = IteratorMode::From(&from, rocksdb::Direction::Reverse);
            self.db.iterator_cf_opt(family, read, mode).peekable()
        };
        let key = version.to_be_bytes();
        let item = iter.next_if(|item| item.as_ref().map_or(true, |(found, _)| **found == key));
        self.iter = Some((iter, version.wrapping_sub(1)));
        Ok(item.transpose()?.map(|(_, raw)| raw))
    }
}

/// Bytes a scan reads ahead: 4 MiB.
const READAHEAD: usize = 4_194_304;

/// Versions each thread reads per window in [`Receipts::back_parallel`].
const PARALLEL_SLICE: u64 = 32_768;

/// Results each thread holds at most in [`Receipts::back_parallel`]: under 1 KiB each in a seed.
/// Four times as many (and as long a range) cost 97 MiB more on mainnet and saved no time; four
/// times fewer took 14 % longer.
const MOST_HELD: usize = 8_192;

/// What one thread of [`Receipts::back_parallel`] read.
struct Slice<T> {
    /// `map`'s results, newest first.
    items: Vec<(u64, T)>,
    /// Receipts read.
    read: u64,
    /// Read down to the bottom of its range.
    reached: bool,
    /// Stopped above the bottom, holding as many results as it may.
    full: bool,
    /// `map`'s error or RocksDB's, after `items`.
    failure: Option<SeedFailure>,
}

#[cfg(test)]
#[path = "receipts_tests.rs"]
mod tests;
