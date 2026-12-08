//! The node's RocksDB, opened as a read-only secondary instance: the node keeps running and
//! writing, and this view stays fixed at the moment it was opened (no catch-up is ever asked),
//! so every family read here is the same ledger version.

use std::path::Path;

use rocksdb::{DB, IteratorMode, Options, ReadOptions};

use crate::SeedFailure;

/// The node's families this reads (names from `state-manager/src/store/column_families.rs`).
pub const SUBSTATES: &str = "substates";
pub const ANCESTRY: &str = "substate_node_ancestry_records";
pub const IDENTIFIERS: &str = "committed_transaction_identifiers";
pub const RECEIPTS: &str = "transaction_receipts";

/// Where earlier fork builds keep the node's write-ahead log, inside the database directory.
const WAL_SUBDIR: &str = "wal";

/// A version's stored receipt and identifiers, as the node encodes them.
pub type StoredTransaction = (Vec<u8>, Vec<u8>);

/// A fixed, read-only view of a node's state database.
#[derive(Debug)]
pub struct NodeDb {
    db: DB,
}

impl NodeDb {
    /// Opens the node's database at `primary` as a secondary whose own small files go to
    /// `secondary` (a directory of ours, never the node's).
    ///
    /// # Errors
    /// RocksDB's (a missing family, a path that is not a node database).
    pub fn open_secondary(primary: &Path, secondary: &Path) -> Result<Self, rocksdb::Error> {
        let mut options = Options::default();
        // A secondary must keep every file open: the node may compact a file away mid-read.
        options.set_max_open_files(-1);
        // Without the node's write-ahead log the view holds only what each family has flushed,
        // each at its own moment: an inconsistent mix. Earlier fork builds keep the log in
        // `<db>/wal`; stock builds keep it in the database directory (the default).
        let wal = primary.join(WAL_SUBDIR);
        if wal.is_dir() {
            options.set_wal_dir(&wal);
        }
        let db = DB::open_cf_as_secondary(
            &options,
            primary,
            secondary,
            [SUBSTATES, ANCESTRY, IDENTIFIERS, RECEIPTS],
        )?;
        Ok(Self { db })
    }

    fn family(&self, name: &str) -> Result<&rocksdb::ColumnFamily, SeedFailure> {
        self.db
            .cf_handle(name)
            .ok_or_else(|| SeedFailure::NodeLayout(format!("column family {name} is not open")))
    }

    /// The last committed version in this view.
    ///
    /// # Errors
    /// RocksDB's, or a key that is not a version.
    pub fn tip(&self) -> Result<Option<u64>, SeedFailure> {
        let mut iter = self
            .db
            .iterator_cf(self.family(IDENTIFIERS)?, IteratorMode::End);
        match iter.next() {
            None => Ok(None),
            Some(item) => {
                let (key, _) = item?;
                let bytes: [u8; 8] = key.as_ref().try_into().map_err(|_| {
                    SeedFailure::NodeLayout("a committed version key is not 8 bytes".into())
                })?;
                Ok(Some(u64::from_be_bytes(bytes)))
            }
        }
    }

    /// The stored receipt and identifiers of `version` (`None`: pruned or not committed).
    ///
    /// # Errors
    /// RocksDB's.
    pub fn receipt_and_identifiers(
        &self,
        version: u64,
    ) -> Result<Option<StoredTransaction>, SeedFailure> {
        let key = version.to_be_bytes();
        let receipt = self.db.get_cf(self.family(RECEIPTS)?, key)?;
        let ids = self.db.get_cf(self.family(IDENTIFIERS)?, key)?;
        Ok(receipt.zip(ids))
    }

    /// Calls `f` on every row of a family, in key order, without filling the block cache.
    ///
    /// # Errors
    /// RocksDB's, or the first error `f` returns.
    pub fn for_each(
        &self,
        family: &str,
        mut f: impl FnMut(&[u8], &[u8]) -> Result<(), SeedFailure>,
    ) -> Result<(), SeedFailure> {
        let mut read = ReadOptions::default();
        read.fill_cache(false);
        read.set_readahead_size(4 << 20);
        let iter = self
            .db
            .iterator_cf_opt(self.family(family)?, read, IteratorMode::Start);
        for item in iter {
            let (key, value) = item?;
            f(&key, &value)?;
        }
        Ok(())
    }
}
