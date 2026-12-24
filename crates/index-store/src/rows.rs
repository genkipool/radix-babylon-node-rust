//! Reading the tables: the same reads over a [`Store`] (each sees what was last committed) or
//! over a [`View`] of it (all see the tables as they were when it was taken).

use rocksdb::{DB, DBIteratorWithThreadMode, DBRawIteratorWithThreadMode, IteratorMode};

use crate::store::{CURSOR_KEY, META};
use crate::{Seeker, Store, StoreError, Table};

/// A key and its value.
pub type Row = (Vec<u8>, Vec<u8>);

/// Where the rows come from; private, so only this crate's types are [`Rows`].
mod source {
    use super::*;

    pub trait Source {
        fn get(&self, family: &str, key: &[u8]) -> Result<Option<Vec<u8>>, StoreError>;
        fn iterator(
            &self,
            family: &str,
            mode: IteratorMode<'_>,
        ) -> DBIteratorWithThreadMode<'_, DB>;
        fn raw_iterator(&self, family: &str) -> DBRawIteratorWithThreadMode<'_, DB>;
    }
}
use source::Source;

impl Source for Store {
    fn get(&self, family: &str, key: &[u8]) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.db().get_cf(self.family(family), key)?)
    }

    fn iterator(&self, family: &str, mode: IteratorMode<'_>) -> DBIteratorWithThreadMode<'_, DB> {
        self.db().iterator_cf(self.family(family), mode)
    }

    fn raw_iterator(&self, family: &str) -> DBRawIteratorWithThreadMode<'_, DB> {
        self.db().raw_iterator_cf(self.family(family))
    }
}

/// A store's tables as they were at one moment (see [`Store::view`]). It keeps the rows it
/// shows from being compacted away, so it suits one request, not a long-lived reader.
pub struct View<'a> {
    store: &'a Store,
    snapshot: rocksdb::Snapshot<'a>,
}

impl<'a> View<'a> {
    pub(crate) fn new(store: &'a Store) -> Self {
        Self {
            store,
            snapshot: store.db().snapshot(),
        }
    }
}

impl std::fmt::Debug for View<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("View")
    }
}

impl Source for View<'_> {
    fn get(&self, family: &str, key: &[u8]) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.snapshot.get_cf(self.store.family(family), key)?)
    }

    fn iterator(&self, family: &str, mode: IteratorMode<'_>) -> DBIteratorWithThreadMode<'_, DB> {
        self.snapshot.iterator_cf(self.store.family(family), mode)
    }

    fn raw_iterator(&self, family: &str) -> DBRawIteratorWithThreadMode<'_, DB> {
        self.snapshot.raw_iterator_cf(self.store.family(family))
    }
}

impl Rows for Store {}
impl Rows for View<'_> {}

/// The reads of a [`Store`] or a [`View`].
pub trait Rows: Source {
    /// The last ledger version applied, if any.
    ///
    /// # Errors
    /// RocksDB's, or a malformed cursor.
    fn cursor(&self) -> Result<Option<u64>, StoreError> {
        match self.get(META, CURSOR_KEY)? {
            None => Ok(None),
            Some(bytes) => {
                let bytes: [u8; 8] = bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| StoreError::BadCursor)?;
                Ok(Some(u64::from_be_bytes(bytes)))
            }
        }
    }

    /// A key's value.
    ///
    /// # Errors
    /// RocksDB's.
    fn lookup(&self, table: Table, key: &[u8]) -> Result<Option<Vec<u8>>, StoreError> {
        self.get(table.cf_name(), key)
    }

    /// Every key and value of a table starting with `prefix`, in key order.
    ///
    /// # Errors
    /// RocksDB's.
    fn scan_prefix(&self, table: Table, prefix: &[u8]) -> Result<Vec<Row>, StoreError> {
        let mut out = Vec::new();
        let iter = self.iterator(
            table.cf_name(),
            rocksdb::IteratorMode::From(prefix, rocksdb::Direction::Forward),
        );
        for item in iter {
            let (key, value) = item?;
            if !key.starts_with(prefix) {
                break;
            }
            out.push((key.to_vec(), value.to_vec()));
        }
        Ok(out)
    }

    /// A table's rows from `from` (inclusive) in key order, at most `limit` of them: a whole
    /// table read in bounded pieces.
    ///
    /// # Errors
    /// RocksDB's.
    fn rows_from(&self, table: Table, from: &[u8], limit: usize) -> Result<Vec<Row>, StoreError> {
        let iter = self.iterator(
            table.cf_name(),
            rocksdb::IteratorMode::From(from, rocksdb::Direction::Forward),
        );
        let mut out = Vec::new();
        for item in iter {
            if out.len() >= limit {
                break;
            }
            let (key, value) = item?;
            out.push((key.to_vec(), value.to_vec()));
        }
        Ok(out)
    }

    /// Rows starting with `prefix`, greatest key first, from `from` down (inclusive; `None`
    /// starts at the prefix's greatest key), at most `limit` of them.
    ///
    /// # Errors
    /// RocksDB's.
    fn scan_prefix_rev(
        &self,
        table: Table,
        prefix: &[u8],
        from: Option<&[u8]>,
        limit: usize,
    ) -> Result<Vec<Row>, StoreError> {
        // Past every key with the prefix: the prefix followed by 0xff bytes longer than any key.
        let end = [prefix, &[0xff; 64]].concat();
        let start = from.unwrap_or(&end);
        let iter = self.iterator(
            table.cf_name(),
            rocksdb::IteratorMode::From(start, rocksdb::Direction::Reverse),
        );
        let mut out = Vec::new();
        for item in iter {
            if out.len() >= limit {
                break;
            }
            let (key, value) = item?;
            if !key.starts_with(prefix) {
                break;
            }
            out.push((key.to_vec(), value.to_vec()));
        }
        Ok(out)
    }

    /// The row with the greatest key at or before `key`, if any.
    ///
    /// # Errors
    /// RocksDB's.
    fn last_at_or_before(&self, table: Table, key: &[u8]) -> Result<Option<Row>, StoreError> {
        nearest(self, table, key, rocksdb::Direction::Reverse)
    }

    /// A reader of `table` that answers many [`Seeker::last_at_or_before`] with one iterator,
    /// instead of building one (over every memtable and SST level) per lookup. It reads the
    /// table as it was when made, so it suits one request, not a long-lived reader.
    #[must_use]
    fn seeker(&self, table: Table) -> Seeker<'_> {
        Seeker(self.raw_iterator(table.cf_name()))
    }

    /// The row with the smallest key at or after `key`, if any.
    ///
    /// # Errors
    /// RocksDB's.
    fn first_at_or_after(&self, table: Table, key: &[u8]) -> Result<Option<Row>, StoreError> {
        nearest(self, table, key, rocksdb::Direction::Forward)
    }

    /// A table's first keys, in key order, all below `before`, at most `limit` of them.
    ///
    /// # Errors
    /// RocksDB's.
    fn keys_before(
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
    fn keys_between(
        &self,
        table: Table,
        from: &[u8],
        before: &[u8],
        limit: usize,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        keys_while(self, table, from, limit, |key| key < before)
    }

    /// A table's keys from `from` (inclusive) to its end, in key order, at most `limit` of them:
    /// a whole table's keys read in bounded pieces, without their values.
    ///
    /// # Errors
    /// RocksDB's.
    fn keys_from(
        &self,
        table: Table,
        from: &[u8],
        limit: usize,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        keys_while(self, table, from, limit, |_| true)
    }

    /// The last row of `prefix` at or before version `at`: (its version, its value). See
    /// [`Seeker::last_versioned`].
    ///
    /// # Errors
    /// RocksDB's.
    fn last_versioned(
        &self,
        table: Table,
        prefix: &[u8],
        at: u64,
    ) -> Result<Option<(u64, Vec<u8>)>, StoreError> {
        self.seeker(table).last_versioned(prefix, at)
    }
}

/// The first row met from `key`, itself included, going `direction`.
fn nearest(
    rows: &(impl Source + ?Sized),
    table: Table,
    key: &[u8],
    direction: rocksdb::Direction,
) -> Result<Option<Row>, StoreError> {
    let mut iter = rows.iterator(table.cf_name(), rocksdb::IteratorMode::From(key, direction));
    Ok(iter
        .next()
        .transpose()?
        .map(|(k, v)| (k.to_vec(), v.to_vec())))
}

/// A table's keys from `from` (inclusive) while `keep` holds, at most `limit` of them.
fn keys_while(
    rows: &(impl Source + ?Sized),
    table: Table,
    from: &[u8],
    limit: usize,
    keep: impl Fn(&[u8]) -> bool,
) -> Result<Vec<Vec<u8>>, StoreError> {
    let iter = rows.iterator(
        table.cf_name(),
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

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
