//! First sightings gathered by a pass that reads newest first: each older one takes the place of
//! the one before, in memory or on disk, so what is left at the end is the oldest.

use std::collections::HashMap;

use radixd_index_store::{Store, Table};

use crate::SeedFailure;
use crate::chunked::Chunked;

/// Sightings held before they go to disk: what many transactions in a row show again is written
/// once for all of them. Some 200 bytes each.
const HELD: usize = 200_000;

/// The oldest sighting of each row so far.
pub(crate) struct Oldest<'s> {
    pub(crate) store: &'s Store,
    /// Those not written yet, each older than the one on disk.
    held: HashMap<(Table, Vec<u8>), Vec<u8>>,
    limit: usize,
}

impl<'s> Oldest<'s> {
    pub(crate) fn new(store: &'s Store) -> Self {
        Self::holding(store, HELD)
    }

    /// One that goes to disk once it holds `limit`.
    pub(crate) fn holding(store: &'s Store, limit: usize) -> Self {
        Self {
            store,
            held: HashMap::new(),
            limit,
        }
    }

    /// One transaction's rows, older than every one added before.
    pub(crate) fn add(
        &mut self,
        rows: impl IntoIterator<Item = (Table, Vec<u8>, Vec<u8>)>,
    ) -> Result<(), SeedFailure> {
        for (table, key, value) in rows {
            self.held.insert((table, key), value);
        }
        if self.held.len() >= self.limit {
            self.write()?;
        }
        Ok(())
    }

    /// Writes what is held.
    pub(crate) fn write(&mut self) -> Result<(), SeedFailure> {
        let mut out = Chunked::new(self.store);
        for ((table, key), value) in self.held.drain() {
            out.push((table, key, value))?;
        }
        Ok(out.flush()?)
    }
}

#[cfg(test)]
#[path = "oldest_tests.rs"]
mod tests;
