//! Emptying a store that holds rows but no cursor: what a seed cut short leaves.

use rocksdb::{IteratorMode, WriteBatch, WriteOptions};

use super::{META, Store, StoreError};
use crate::{Rows, Table};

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

    /// Deletes seeded rows, in one atomic write and without a cursor (as [`Store::seed`]).
    ///
    /// # Errors
    /// RocksDB's, or [`StoreError::AlreadyFollowing`] once a cursor exists.
    pub fn seed_delete(&self, rows: &[(Table, Vec<u8>)]) -> Result<(), StoreError> {
        if let Some(cursor) = self.cursor()? {
            return Err(StoreError::AlreadyFollowing { cursor });
        }
        let mut write = WriteBatch::default();
        for (table, key) in rows {
            write.delete_cf(self.family(table.cf_name()), key);
        }
        self.db.write(write)?;
        Ok(())
    }

    /// Deletes every row of `table` whose key starts with `prefix`, then compacts that range
    /// so the space comes back: a seed's scratch rows once it is done with them.
    ///
    /// # Errors
    /// RocksDB's, or [`StoreError::AlreadyFollowing`] once a cursor exists.
    pub fn seed_clear(&self, table: Table, prefix: &[u8]) -> Result<(), StoreError> {
        if let Some(cursor) = self.cursor()? {
            return Err(StoreError::AlreadyFollowing { cursor });
        }
        let family = self.family(table.cf_name());
        // Past every key with the prefix: the prefix followed by 0xff bytes longer than any key.
        let end = [prefix, &[0xff; 64]].concat();
        self.db.delete_range_cf(family, prefix, &end)?;
        self.db.compact_range_cf(family, Some(prefix), Some(&end));
        Ok(())
    }
}
