//! Backward scans over the stored receipts, on one thread or several.

use super::*;

impl Receipts<'_> {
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
        read.set_readahead_size(4 << 20);
        let from = (below - 1).to_be_bytes();
        let family = self.db.cf_handle(RECEIPTS).ok_or_else(|| {
            SeedFailure::NodeLayout(format!("column family {RECEIPTS} is not open"))
        })?;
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
    /// range per thread, `map` runs on every receipt in those threads, and `sink` then gets what
    /// `map` gave, newest first, in this thread. Stops, as the one-thread scan would, where
    /// `sink` returns `Ok(true)`, at the first missing (pruned) version or at the newest error.
    /// Gives how many receipts the one-thread scan would have read (below `below` down to the
    /// last one handed on). Memory grows with what `map` gives for one window, not the scan.
    ///
    /// # Errors
    /// RocksDB's, a key that is not a version, or the newest error of `map` or `sink`.
    pub fn back_parallel<T: Send>(
        &self,
        below: u64,
        count: u64,
        threads: usize,
        map: impl Fn(u64, &[u8]) -> Result<Option<T>, SeedFailure> + Sync,
        mut sink: impl FnMut(u64, T) -> Result<bool, SeedFailure>,
    ) -> Result<u64, SeedFailure> {
        let threads = threads.max(1) as u64;
        let bottom = below.saturating_sub(count);
        let mut high = below;
        while high > bottom {
            let window = (threads * PARALLEL_SLICE).min(high - bottom);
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
                    .map(|&(from, to)| scope.spawn(move || self.read_slice(from, to, map)))
                    .collect();
                workers
                    .into_iter()
                    .map(|w| {
                        w.join().unwrap_or_else(|_| Slice {
                            items: Vec::new(),
                            read: 0,
                            reached: false,
                            failure: Some(SeedFailure::NodeLayout(
                                "a receipt-scan thread panicked".into(),
                            )),
                        })
                    })
                    .collect()
            });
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
                if !slice.reached {
                    // A missing version: the one-thread scan read down to just above it.
                    return Ok(below - (to - slice.read));
                }
            }
            high = low;
        }
        Ok(below - bottom)
    }

    /// One thread's part of [`Receipts::back_parallel`]: the receipts in `from..to`, newest
    /// first, until a missing version or `map`'s first error.
    fn read_slice<T>(
        &self,
        from: u64,
        to: u64,
        map: &(impl Fn(u64, &[u8]) -> Result<Option<T>, SeedFailure> + Sync),
    ) -> Slice<T> {
        let mut out = Slice {
            items: Vec::new(),
            read: 0,
            reached: false,
            failure: None,
        };
        let scanned = self.back(to, |version, bytes| {
            out.read += 1;
            if let Some(item) = map(version, bytes)? {
                out.items.push((version, item));
            }
            out.reached = version <= from;
            Ok(out.reached)
        });
        if let Err(failure) = scanned {
            out.failure = Some(failure);
            out.reached = false;
        }
        out
    }
}

/// Versions each thread reads per window in [`Receipts::back_parallel`].
const PARALLEL_SLICE: u64 = 131_072;

/// What one thread of [`Receipts::back_parallel`] read.
struct Slice<T> {
    /// `map`'s results, newest first.
    items: Vec<(u64, T)>,
    /// Receipts read.
    read: u64,
    /// Read down to the bottom of its range.
    reached: bool,
    /// `map`'s error or RocksDB's, after `items`.
    failure: Option<SeedFailure>,
}
