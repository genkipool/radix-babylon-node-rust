//! The RocksDB side: open the tables, read the cursor, apply a batch atomically.

use std::path::Path;

use rocksdb::{ColumnFamilyDescriptor, DB, Options, WriteBatch, WriteOptions};

use crate::{Batch, Table};

/// A key and its value.
pub type Row = (Vec<u8>, Vec<u8>);

const META: &str = "meta";
const CURSOR_KEY: &[u8] = b"cursor";

/// All memtables together, across every family. Without it each of the ~40 families keeps up
/// to 2 × 64 MiB unflushed, so a node that writes a little at a time grows by its write rate
/// (measured: ~1 MiB/h of RSS on mainnet) until each family reaches 64 MiB: several GiB at worst.
pub(crate) const MEMTABLE_BUDGET: usize = 256 << 20;
/// All write-ahead logs together. A family that seldom writes keeps old logs alive until it
/// flushes (67 logs, 6 GB, after a mainnet seed); past this size RocksDB flushes it.
pub(crate) const WAL_BUDGET: u64 = 512 << 20;

/// Why the store refused or failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// RocksDB's own error, as text.
    Rocks(String),
    /// A batch that does not start right after the cursor (a stretch would be missing).
    Gap { cursor: u64, first: u64 },
    /// A batch that overlaps the cursor without being wholly behind it.
    Overlap { cursor: u64, first: u64, last: u64 },
    /// The stored cursor is not 8 bytes.
    BadCursor,
    /// Seed rows offered to a store that already follows the ledger (it has a cursor).
    AlreadyFollowing { cursor: u64 },
}

impl From<rocksdb::Error> for StoreError {
    fn from(e: rocksdb::Error) -> Self {
        Self::Rocks(e.into_string())
    }
}

/// What [`Store::commit`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// Written; the cursor is now the batch's last version.
    Written,
    /// Already behind the cursor: nothing written (a replay after a restart).
    AlreadyApplied,
}

/// The indexer's database.
#[derive(Debug)]
pub struct Store {
    db: DB,
    sync: bool,
}

impl Store {
    /// Opens (creating if needed) the tables at `path`. With `sync`, every batch is flushed to
    /// disk before `commit` returns.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn open(path: &Path, sync: bool) -> Result<Self, StoreError> {
        let mut options = Options::default();
        options.create_if_missing(true);
        options.create_missing_column_families(true);
        options.set_compression_type(rocksdb::DBCompressionType::Zstd);
        options.set_db_write_buffer_size(MEMTABLE_BUDGET);
        options.set_max_total_wal_size(WAL_BUDGET);
        // A seed looks up its spilled entries once per receipt write, nearly all of them
        // absent: a Bloom filter answers those without reading a block.
        let mut pending = options.clone();
        let mut blocks = rocksdb::BlockBasedOptions::default();
        blocks.set_bloom_filter(10.0, false);
        pending.set_block_based_table_factory(&blocks);
        let families = std::iter::once(META)
            .chain(Table::ALL.iter().map(|t| t.cf_name()))
            .map(|name| {
                let options = if name == Table::SeedPending.cf_name() {
                    pending.clone()
                } else {
                    options.clone()
                };
                ColumnFamilyDescriptor::new(name, options)
            });
        let db = DB::open_cf_descriptors(&options, path, families)?;
        Ok(Self { db, sync })
    }

    fn family(&self, name: &str) -> &rocksdb::ColumnFamily {
        // Every family is created by `open`, so a missing one is a bug, not a runtime state.
        self.db
            .cf_handle(name)
            .unwrap_or_else(|| unreachable!("column family {name} is opened"))
    }

    /// The last ledger version applied, if any.
    ///
    /// # Errors
    /// RocksDB's, or a malformed cursor.
    pub fn cursor(&self) -> Result<Option<u64>, StoreError> {
        match self.db.get_cf(self.family(META), CURSOR_KEY)? {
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

    /// Writes a batch and moves the cursor to its last version, all in one atomic write. The
    /// first batch may start anywhere (an indexer may start from a trusted epoch); after that
    /// each batch must start right after the cursor, and one wholly behind it is skipped.
    ///
    /// # Errors
    /// RocksDB's, a gap or a partial overlap.
    pub fn commit(&self, batch: &Batch) -> Result<Applied, StoreError> {
        if let Some(cursor) = self.cursor()? {
            if batch.last() <= cursor {
                return Ok(Applied::AlreadyApplied);
            }
            if batch.first() <= cursor {
                return Err(StoreError::Overlap {
                    cursor,
                    first: batch.first(),
                    last: batch.last(),
                });
            }
            if batch.first() != cursor + 1 {
                return Err(StoreError::Gap {
                    cursor,
                    first: batch.first(),
                });
            }
        }
        let mut write = WriteBatch::default();
        for (table, key, value) in batch.in_order() {
            match value {
                Some(value) => write.put_cf(self.family(table.cf_name()), key, value),
                None => write.delete_cf(self.family(table.cf_name()), key),
            }
        }
        write.put_cf(self.family(META), CURSOR_KEY, batch.last().to_be_bytes());
        let mut options = WriteOptions::default();
        options.set_sync(self.sync);
        self.db.write_opt(write, &options)?;
        Ok(Applied::Written)
    }

    /// Writes rows taken from a state snapshot, in one atomic write, without a cursor: a store
    /// is seeded this way only before it follows the ledger, and the seed ends with a normal
    /// [`Store::commit`] whose cursor is the snapshot's version. A seed cut short leaves rows of
    /// its own tip, which a seed at a newer tip would not all overwrite: clear them first
    /// ([`Store::clear_unfollowed`]).
    ///
    /// # Errors
    /// RocksDB's, or [`StoreError::AlreadyFollowing`] once a cursor exists.
    pub fn seed(&self, rows: &[(Table, Vec<u8>, Vec<u8>)]) -> Result<(), StoreError> {
        if let Some(cursor) = self.cursor()? {
            return Err(StoreError::AlreadyFollowing { cursor });
        }
        let mut write = WriteBatch::default();
        for (table, key, value) in rows {
            write.put_cf(self.family(table.cf_name()), key, value);
        }
        let mut options = WriteOptions::default();
        options.set_sync(self.sync);
        self.db.write_opt(write, &options)?;
        Ok(())
    }

    /// Moves seeded rows, in one atomic write and without a cursor (as [`Store::seed`]): each
    /// `(table, from, to)` takes the row at `from` and writes its value at `to`. A row already
    /// moved (absent at `from`) is left alone, so a seed cut short can run it again.
    ///
    /// # Errors
    /// RocksDB's, or [`StoreError::AlreadyFollowing`] once a cursor exists.
    pub fn seed_moves(&self, moves: &[(Table, Vec<u8>, Vec<u8>)]) -> Result<(), StoreError> {
        if let Some(cursor) = self.cursor()? {
            return Err(StoreError::AlreadyFollowing { cursor });
        }
        let mut write = WriteBatch::default();
        for (table, from, to) in moves {
            let family = self.family(table.cf_name());
            if let Some(value) = self.db.get_cf(family, from)? {
                write.delete_cf(family, from);
                write.put_cf(family, to, value);
            }
        }
        let mut options = WriteOptions::default();
        options.set_sync(self.sync);
        self.db.write_opt(write, &options)?;
        Ok(())
    }

    /// A key's value.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn lookup(&self, table: Table, key: &[u8]) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.db.get_cf(self.family(table.cf_name()), key)?)
    }

    /// Every key and value of a table starting with `prefix`, in key order.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn scan_prefix(&self, table: Table, prefix: &[u8]) -> Result<Vec<Row>, StoreError> {
        let mut out = Vec::new();
        let iter = self.db.iterator_cf(
            self.family(table.cf_name()),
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
    pub fn rows_from(
        &self,
        table: Table,
        from: &[u8],
        limit: usize,
    ) -> Result<Vec<Row>, StoreError> {
        let iter = self.db.iterator_cf(
            self.family(table.cf_name()),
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
    pub fn scan_prefix_rev(
        &self,
        table: Table,
        prefix: &[u8],
        from: Option<&[u8]>,
        limit: usize,
    ) -> Result<Vec<Row>, StoreError> {
        // Past every key with the prefix: the prefix followed by 0xff bytes longer than any key.
        let end = [prefix, &[0xff; 64]].concat();
        let start = from.unwrap_or(&end);
        let iter = self.db.iterator_cf(
            self.family(table.cf_name()),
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
    pub fn last_at_or_before(&self, table: Table, key: &[u8]) -> Result<Option<Row>, StoreError> {
        let mut iter = self.db.iterator_cf(
            self.family(table.cf_name()),
            rocksdb::IteratorMode::From(key, rocksdb::Direction::Reverse),
        );
        Ok(iter
            .next()
            .transpose()?
            .map(|(k, v)| (k.to_vec(), v.to_vec())))
    }

    /// A reader of `table` that answers many [`Seeker::last_at_or_before`] with one iterator,
    /// instead of building one (over every memtable and SST level) per lookup. It reads the
    /// table as it was when made, so it suits one request, not a long-lived reader.
    #[must_use]
    pub fn seeker(&self, table: Table) -> Seeker<'_> {
        Seeker(self.db.raw_iterator_cf(self.family(table.cf_name())))
    }

    /// The row with the smallest key at or after `key`, if any.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn first_at_or_after(&self, table: Table, key: &[u8]) -> Result<Option<Row>, StoreError> {
        let mut iter = self.db.iterator_cf(
            self.family(table.cf_name()),
            rocksdb::IteratorMode::From(key, rocksdb::Direction::Forward),
        );
        Ok(iter
            .next()
            .transpose()?
            .map(|(k, v)| (k.to_vec(), v.to_vec())))
    }

    /// A table's size: (estimated keys, bytes on disk in SST files, bytes still in memtables).
    ///
    /// # Errors
    /// RocksDB's.
    pub fn table_size(&self, table: Table) -> Result<(u64, u64, u64), StoreError> {
        let cf = self.family(table.cf_name());
        let property = |name: &str| -> Result<u64, StoreError> {
            Ok(self.db.property_int_value_cf(cf, name)?.unwrap_or(0))
        };
        Ok((
            property("rocksdb.estimate-num-keys")?,
            property("rocksdb.total-sst-files-size")?,
            property("rocksdb.size-all-mem-tables")?,
        ))
    }

    /// Bytes held by every family's memtables right now (active, unflushed and pinned).
    ///
    /// # Errors
    /// RocksDB's.
    pub fn memtable_bytes(&self) -> Result<u64, StoreError> {
        std::iter::once(META)
            .chain(Table::ALL.iter().map(|t| t.cf_name()))
            .try_fold(0u64, |sum, name| {
                let bytes = self
                    .db
                    .property_int_value_cf(self.family(name), "rocksdb.size-all-mem-tables")?
                    .unwrap_or(0);
                Ok(sum.saturating_add(bytes))
            })
    }
}

#[path = "store_clear.rs"]
mod clear;
#[path = "store_keys.rs"]
mod keys;

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;

/// One table's reverse lookups over a single iterator: see [`Store::seeker`].
pub struct Seeker<'a>(rocksdb::DBRawIteratorWithThreadMode<'a, DB>);

impl std::fmt::Debug for Seeker<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seeker")
    }
}

impl Seeker<'_> {
    /// The row with the greatest key at or before `key`, if any: [`Store::last_at_or_before`].
    ///
    /// # Errors
    /// RocksDB's.
    pub fn last_at_or_before(&mut self, key: &[u8]) -> Result<Option<Row>, StoreError> {
        self.0.seek_for_prev(key);
        match (self.0.key(), self.0.value()) {
            (Some(k), Some(v)) => Ok(Some((k.to_vec(), v.to_vec()))),
            _ => self.0.status().map(|()| None).map_err(StoreError::from),
        }
    }
}
