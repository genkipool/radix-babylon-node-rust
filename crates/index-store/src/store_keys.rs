//! Reading a table's keys without their values, in bounded pieces.

use super::{Store, StoreError};
use crate::Table;

impl Store {
    /// A table's first keys, in key order, all below `before`, at most `limit` of them.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn keys_before(
        &self,
        table: Table,
        before: &[u8],
        limit: usize,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        self.keys_between(table, &[], before, limit)
    }

    /// A table's keys from `from` (inclusive) to `before` (exclusive), in key order, at most
    /// `limit` of them.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn keys_between(
        &self,
        table: Table,
        from: &[u8],
        before: &[u8],
        limit: usize,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        self.keys_while(table, from, limit, |key| key < before)
    }

    /// A table's keys from `from` (inclusive) to its end, in key order, at most `limit` of them:
    /// a whole table's keys read in bounded pieces, without their values.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn keys_from(
        &self,
        table: Table,
        from: &[u8],
        limit: usize,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        self.keys_while(table, from, limit, |_| true)
    }

    fn keys_while(
        &self,
        table: Table,
        from: &[u8],
        limit: usize,
        keep: impl Fn(&[u8]) -> bool,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        let iter = self.db.iterator_cf(
            self.family(table.cf_name()),
            rocksdb::IteratorMode::From(from, rocksdb::Direction::Forward),
        );
        let mut out = Vec::new();
        for item in iter {
            if out.len() >= limit {
                break;
            }
            let (key, _) = item?;
            if !keep(&key) {
                break;
            }
            out.push(key.to_vec());
        }
        Ok(out)
    }
}
