//! Emptying a store that holds rows but no cursor: what a seed cut short leaves.

use rocksdb::{IteratorMode, WriteBatch, WriteOptions};

use super::{META, Store, StoreError};
use crate::Table;

impl Store {
    /// Deletes every row of a store that has no cursor, in one atomic write, then compacts the
    /// tables so the space comes back. Such rows are left by a seed cut short: they describe
    /// the ledger at that seed's tip, and a later seed at a newer tip only writes what exists
    /// then, so whatever was gone in between would stay. Returns whether anything was deleted.
    ///
    /// # Errors
    /// RocksDB's, or [`StoreError::AlreadyFollowing`] once a cursor exists.
    pub fn clear_unfollowed(&self) -> Result<bool, StoreError> {
        if let Some(cursor) = self.cursor()? {
            return Err(StoreError::AlreadyFollowing { cursor });
        }
        let names = || std::iter::once(META).chain(Table::ALL.iter().map(|t| t.cf_name()));
        let mut write = WriteBatch::default();
        let mut cleared = false;
        for name in names() {
            let family = self.family(name);
            let first = self.db.iterator_cf(family, IteratorMode::Start).next();
            let last = self.db.iterator_cf(family, IteratorMode::End).next();
            if let (Some(first), Some(last)) = (first, last) {
                let (first, last) = (first?.0, last?.0);
                // The range's end is not deleted by the range itself.
                write.delete_range_cf(family, &first, &last);
                write.delete_cf(family, &last);
                cleared = true;
            }
        }
        if !cleared {
            return Ok(false);
        }
        let mut options = WriteOptions::default();
        options.set_sync(true);
        self.db.write_opt(write, &options)?;
        for name in names() {
            self.db
                .compact_range_cf(self.family(name), None::<&[u8]>, None::<&[u8]>);
        }
        Ok(true)
    }
}
