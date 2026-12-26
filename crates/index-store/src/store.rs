//! The RocksDB side: open the tables, read the cursor, apply a batch atomically.

use std::path::Path;
use std::sync::Arc;

use rocksdb::{ColumnFamilyDescriptor, DB, Options, WriteBatch, WriteOptions};

use crate::{Batch, Rows, Table, View};

pub(crate) const META: &str = "meta";
pub(crate) const CURSOR_KEY: &[u8] = b"cursor";
/// What the rows were written as ([`clear::format_name`]), from the first cursor on.
pub(crate) const FORMAT_KEY: &[u8] = b"format";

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
    Gap {
        /// The last version the store holds.
        cursor: u64,
        /// The batch's first version.
        first: u64,
    },
    /// A batch that overlaps the cursor without being wholly behind it.
    Overlap {
        /// The last version the store holds.
        cursor: u64,
        /// The batch's first version.
        first: u64,
        /// The batch's last version.
        last: u64,
    },
    /// The stored cursor is not 8 bytes.
    BadCursor,
    /// Seed rows offered to a store that already follows the ledger (it has a cursor).
    AlreadyFollowing {
        /// The last version the store holds.
        cursor: u64,
    },
}

/// RocksDB's words as they are; the rest are this program's own faults, by their names.
impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rocks(text) => f.write_str(text),
            other => write!(f, "{other:?}"),
        }
    }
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

/// The indexer's database. Its clones share it: it closes when the last one goes.
#[derive(Debug, Clone)]
pub struct Store {
    db: Arc<DB>,
    sync: bool,
    /// Families another `radixd` left here, none of [`Table::ALL`].
    unknown: Vec<String>,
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
        // RocksDB opens a database only with every family it has: those another `radixd` kept too.
        let known = || std::iter::once(META).chain(Table::ALL.iter().map(|t| t.cf_name()));
        let mut unknown = DB::list_cf(&options, path).unwrap_or_default();
        unknown.retain(|name| name != "default" && known().all(|k| k != name));
        let families = known()
            .chain(unknown.iter().map(String::as_str))
            .map(|name| {
                let options = if name == Table::SeedPending.cf_name() {
                    pending.clone()
                } else {
                    options.clone()
                };
                ColumnFamilyDescriptor::new(name, options)
            });
        let db = DB::open_cf_descriptors(&options, path, families)?;
        Ok(Self {
            db: Arc::new(db),
            sync,
            unknown,
        })
    }

    /// The tables as they are now, all of them at once: what is committed later does not show in
    /// it. For an answer that reads more than one row and must be of one ledger state.
    #[must_use]
    pub fn view(&self) -> View<'_> {
        View::new(self)
    }

    pub(crate) fn db(&self) -> &DB {
        &self.db
    }

    pub(crate) fn family(&self, name: &str) -> &rocksdb::ColumnFamily {
        // Every family is created by `open`, so a missing one is a bug, not a runtime state.
        self.db
            .cf_handle(name)
            .unwrap_or_else(|| unreachable!("column family {name} is opened"))
    }

    /// Writes a batch and moves the cursor to its last version, all in one atomic write. The
    /// first batch may start anywhere (an indexer may start from a trusted epoch); after that
    /// each batch must start right after the cursor, and one wholly behind it is skipped.
    ///
    /// # Errors
    /// RocksDB's, a gap or a partial overlap.
    pub fn commit(&self, batch: &Batch) -> Result<Applied, StoreError> {
        let cursor = self.cursor()?;
        if let Some(cursor) = cursor {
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
        if cursor.is_none() {
            write.put_cf(self.family(META), FORMAT_KEY, clear::format_name());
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

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
