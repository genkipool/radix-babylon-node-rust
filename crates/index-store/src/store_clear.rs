//! Emptying a store that holds rows but no cursor: what a seed cut short leaves, and what
//! another `radixd` wrote in a format that is not this one's.

use rocksdb::{IteratorMode, WriteBatch, WriteOptions};

use super::{CURSOR_KEY, FORMAT_KEY, META, Store, StoreError};
use crate::{Rows, Table};

/// Raised when rows already in a table change their meaning or bytes, or a table must hold rows
/// that an index already made lacks. A table added, removed or
/// renamed needs nothing: the tables are part of the format too.
const FORMAT: u32 = 4;

/// The format of the rows this build writes: [`FORMAT`] and the tables' names.
pub(super) fn format_name() -> String {
    let tables: Vec<_> = Table::ALL.iter().map(|t| t.cf_name()).collect();
    format!("{FORMAT}:{}", tables.join(","))
}

impl Store {
    /// Takes the cursor off a store whose rows another format wrote (or an earlier build, which
    /// wrote none down), so that it is emptied and filled again as one a seed left half done:
    /// followed on, its new tables would lack all that came before. Returns whether it did.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn unfollow_other_format(&self) -> Result<bool, StoreError> {
        let meta = self.family(META);
        let format = self.db.get_cf(meta, FORMAT_KEY)?;
        if self.cursor()?.is_none() || format.as_deref() == Some(format_name().as_bytes()) {
            return Ok(false);
        }
        self.unfollow()?;
        Ok(true)
    }

    /// Takes the cursor off, so that the store is emptied and filled again as one a seed left
    /// half done, also if this process ends before that.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn unfollow(&self) -> Result<(), StoreError> {
        let mut options = WriteOptions::default();
        options.set_sync(true);
        let meta = self.family(META);
        Ok(self.db.delete_cf_opt(meta, CURSOR_KEY, &options)?)
    }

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
        let names = || {
            let tables = Table::ALL.iter().map(|t| t.cf_name());
            let unknown = self.unknown.iter().map(String::as_str);
            std::iter::once(META).chain(tables).chain(unknown)
        };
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

#[cfg(test)]
#[path = "store_format_tests.rs"]
mod tests;
