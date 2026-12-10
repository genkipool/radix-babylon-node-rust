//! The node's RocksDB, opened as a read-only secondary instance: the node keeps running and
//! writing, and this view stays fixed at the moment it was opened (no catch-up is ever asked),
//! so every family read here is the same ledger version.

use std::path::Path;

use std::cell::RefCell;

use radix_common::prelude::scrypto_decode;
use radix_substate_store_impls::state_tree::entity_tier::EntityTier;
use radix_substate_store_impls::state_tree::tree_store::{
    ReadableTreeStore, StoredTreeNodeKey, TreeNode, VersionedTreeNode, encode_key,
};
use radix_substate_store_interface::interface::DbSortKey;
use rocksdb::{BlockBasedOptions, Cache, DB, IteratorMode, Options, ReadOptions};
use sbor::Versioned;

use crate::SeedFailure;
use crate::rules::SeedError;

/// The node's families this reads (names from `state-manager/src/store/column_families.rs`).
pub const SUBSTATES: &str = "substates";
pub const ANCESTRY: &str = "substate_node_ancestry_records";
pub const IDENTIFIERS: &str = "committed_transaction_identifiers";
pub const RECEIPTS: &str = "transaction_receipts";
pub const TREE: &str = "state_hash_tree_nodes";
pub const RAW_TRANSACTIONS: &str = "raw_ledger_transactions";
/// Optional: only on nodes with `db.account_change_index.enable`.
pub const ACCOUNT_CHANGES: &str = "account_change_state_versions";

/// Where earlier fork builds keep the node's write-ahead log, inside the database directory.
const WAL_SUBDIR: &str = "wal";

/// A version's stored receipt and identifiers, as the node encodes them.
pub type StoredTransaction = (Vec<u8>, Vec<u8>);

/// A fixed, read-only view of a node's state database.
#[derive(Debug)]
pub struct NodeDb {
    db: DB,
    has_account_changes: bool,
    /// State-tree leaf lookups made, tree nodes read for them, and the time they took.
    leaf_lookups: std::cell::Cell<u64>,
    tree_reads: std::cell::Cell<u64>,
    leaf_time: std::cell::Cell<std::time::Duration>,
    /// Tree nodes already read, by stored key. A stored key names one version of a node, so
    /// its content never changes; lookups come in key order and share their upper levels.
    /// Emptied when full.
    tree_cache: RefCell<std::collections::HashMap<Vec<u8>, TreeNode>>,
}

/// Tree nodes kept in [`NodeDb`]'s cache at most.
const TREE_CACHE: usize = 65_536;

impl NodeDb {
    /// Opens the node's database at `primary` as a secondary whose own small files go to
    /// `secondary` (a directory of ours, never the node's).
    ///
    /// # Errors
    /// RocksDB's (a missing family, a path that is not a node database).
    pub fn open_secondary(primary: &Path, secondary: &Path) -> Result<Self, rocksdb::Error> {
        Self::open_secondary_with(primary, secondary, None)
    }

    /// As [`Self::open_secondary`]; with `index_cache` (bytes) the open files' index and filter
    /// blocks go into a block cache of that size instead of staying loaded for every file
    /// (on mainnet those of `transaction_receipts` alone take ~740 MiB).
    ///
    /// # Errors
    /// RocksDB's (a missing family, a path that is not a node database).
    pub fn open_secondary_with(
        primary: &Path,
        secondary: &Path,
        index_cache: Option<usize>,
    ) -> Result<Self, rocksdb::Error> {
        let mut options = Options::default();
        if let Some(bytes) = index_cache {
            let mut table = BlockBasedOptions::default();
            table.set_block_cache(&Cache::new_lru_cache(bytes));
            table.set_cache_index_and_filter_blocks(true);
            table.set_pin_l0_filter_and_index_blocks_in_cache(true);
            options.set_block_based_table_factory(&table);
        }
        // A secondary must keep every file open: the node may compact a file away mid-read.
        options.set_max_open_files(-1);
        // Without the node's write-ahead log the view holds only what each family has flushed,
        // each at its own moment: an inconsistent mix. Earlier fork builds keep the log in
        // `<db>/wal`; stock builds keep it in the database directory (the default).
        let wal = primary.join(WAL_SUBDIR);
        if wal.is_dir() {
            options.set_wal_dir(&wal);
        }
        let mut families = vec![
            SUBSTATES,
            ANCESTRY,
            IDENTIFIERS,
            RECEIPTS,
            TREE,
            RAW_TRANSACTIONS,
        ];
        let has_account_changes = DB::list_cf(&options, primary)?
            .iter()
            .any(|name| name == ACCOUNT_CHANGES);
        if has_account_changes {
            families.push(ACCOUNT_CHANGES);
        }
        // Each family takes these options too (opening by name would give them the defaults,
        // and the index cache would not apply).
        let descriptors = families
            .into_iter()
            .map(|name| rocksdb::ColumnFamilyDescriptor::new(name, options.clone()));
        let db = DB::open_cf_descriptors_as_secondary(&options, primary, secondary, descriptors)?;
        Ok(Self {
            db,
            has_account_changes,
            leaf_lookups: std::cell::Cell::new(0),
            tree_reads: std::cell::Cell::new(0),
            leaf_time: std::cell::Cell::new(std::time::Duration::ZERO),
            tree_cache: RefCell::new(std::collections::HashMap::new()),
        })
    }

    /// Memory RocksDB holds for this view's open files, per family: their readers' index and
    /// filter blocks (`rocksdb.estimate-table-readers-mem`), and the memtables read from the
    /// node's log (`rocksdb.cur-size-all-mem-tables`). Families whose figures cannot be read are
    /// left out.
    #[must_use]
    pub fn reader_memory(&self) -> Vec<(&'static str, u64, u64)> {
        let mut families = vec![
            SUBSTATES,
            ANCESTRY,
            IDENTIFIERS,
            RECEIPTS,
            TREE,
            RAW_TRANSACTIONS,
        ];
        if self.has_account_changes {
            families.push(ACCOUNT_CHANGES);
        }
        families
            .into_iter()
            .filter_map(|name| {
                let family = self.db.cf_handle(name)?;
                let readers = self
                    .db
                    .property_int_value_cf(family, "rocksdb.estimate-table-readers-mem")
                    .ok()??;
                let memtables = self
                    .db
                    .property_int_value_cf(family, "rocksdb.cur-size-all-mem-tables")
                    .ok()??;
                Some((name, readers, memtables))
            })
            .collect()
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

    /// The stored raw transaction of `version` (`None`: pruned or not committed).
    ///
    /// # Errors
    /// RocksDB's.
    pub fn raw_transaction(&self, version: u64) -> Result<Option<Vec<u8>>, SeedFailure> {
        Ok(self
            .db
            .get_cf(self.family(RAW_TRANSACTIONS)?, version.to_be_bytes())?)
    }

    /// Calls `f` on the stored receipts below `below`, newest first and one after another, until
    /// `f` returns `Ok(true)` or a version is missing (pruned): one reverse scan, not a lookup
    /// per version, and without filling the block cache.
    ///
    /// # Errors
    /// RocksDB's, a key that is not a version, or the first error `f` returns.
    pub fn receipts_back(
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
        let iter = self.db.iterator_cf_opt(
            self.family(RECEIPTS)?,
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

/// The node's state tree read through this view; the first failure is kept, since the engine's
/// tree reader only understands "present or not".
struct TreeView<'a> {
    db: &'a NodeDb,
    failure: RefCell<Option<String>>,
}

impl ReadableTreeStore for TreeView<'_> {
    fn get_node(&self, key: &StoredTreeNodeKey) -> Option<TreeNode> {
        let stored = encode_key(key);
        if let Some(node) = self.db.tree_cache.borrow().get(&stored) {
            return Some(node.clone());
        }
        let read = || -> Result<Option<TreeNode>, String> {
            let family = self.db.family(TREE).map_err(|e| format!("{e:?}"))?;
            self.db.tree_reads.set(self.db.tree_reads.get() + 1);
            let Some(bytes) = self
                .db
                .db
                .get_cf(family, &stored)
                .map_err(|e| e.into_string())?
            else {
                return Ok(None);
            };
            let node = scrypto_decode::<VersionedTreeNode>(&bytes)
                .map(VersionedTreeNode::fully_update_and_into_latest_version)
                .map_err(|e| format!("tree node {:?}: {e:?}", key.version()))?;
            let mut cache = self.db.tree_cache.borrow_mut();
            if cache.len() >= TREE_CACHE {
                cache.clear();
            }
            cache.insert(stored.clone(), node.clone());
            Ok(Some(node))
        };
        match read() {
            Ok(node) => node,
            Err(e) => {
                self.failure.borrow_mut().get_or_insert(e);
                None
            }
        }
    }
}

impl NodeDb {
    /// The version that last wrote a substate (`node_key`, partition, sort key), as the state
    /// tree rooted at `tip` records it.
    ///
    /// # Errors
    /// [`SeedError::Tree`] when the tree has no leaf for it or a node cannot be read.
    pub fn upsert_version(
        &self,
        tip: u64,
        (node_key, partition, sort): (Vec<u8>, u8, Vec<u8>),
    ) -> Result<u64, SeedError> {
        let started = std::time::Instant::now();
        let found = self.upsert_version_timed(tip, (node_key, partition, sort));
        self.leaf_lookups.set(self.leaf_lookups.get() + 1);
        self.leaf_time.set(self.leaf_time.get() + started.elapsed());
        found
    }

    /// A substate's current value: `node`'s `partition` at `sort` (a field's index, or a map
    /// key behind its hash prefix, as the node stores it).
    ///
    /// # Errors
    /// RocksDB's, or a missing family.
    pub fn substate(
        &self,
        node: &radix_common::types::NodeId,
        partition: u8,
        sort: &[u8],
    ) -> Result<Option<Vec<u8>>, SeedFailure> {
        let node_key = crate::rules::node_key(node);
        let length = u8::try_from(node_key.len())
            .map_err(|_| SeedFailure::NodeLayout("a node key longer than 255".into()))?;
        let key = [&[length][..], &node_key, &[partition], sort].concat();
        let family = self
            .db
            .cf_handle(SUBSTATES)
            .ok_or_else(|| SeedFailure::NodeLayout(format!("no {SUBSTATES} family")))?;
        Ok(self.db.get_cf(family, key)?)
    }

    /// A map key as the node stores it: behind the first 20 bytes of its hash.
    #[must_use]
    pub fn map_sort_key(key: &[u8]) -> Vec<u8> {
        [&radix_common::crypto::hash(key).0[..20], key].concat()
    }

    /// Leaf lookups made so far, the tree nodes they read, and their total time.
    #[must_use]
    pub fn leaf_stats(&self) -> (u64, u64, std::time::Duration) {
        (
            self.leaf_lookups.get(),
            self.tree_reads.get(),
            self.leaf_time.get(),
        )
    }

    fn upsert_version_timed(
        &self,
        tip: u64,
        (node_key, partition, sort): (Vec<u8>, u8, Vec<u8>),
    ) -> Result<u64, SeedError> {
        let view = TreeView {
            db: self,
            failure: RefCell::new(None),
        };
        let summary = EntityTier::new(&view, Some(tip))
            .get_entity_partition_tier(node_key.clone())
            .get_partition_substate_tier(partition)
            .get_substate_summary(&DbSortKey(sort));
        if let Some(e) = view.failure.take() {
            return Err(SeedError::Tree(e));
        }
        summary.map(|s| s.upsert_version).ok_or_else(|| {
            SeedError::Tree(format!(
                "no leaf at {tip} for {} partition {partition}",
                hex_of(&node_key)
            ))
        })
    }
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl NodeDb {
    /// Calls `f` on the versions before `before` at which `account`'s balances changed, newest
    /// first, as the node's account change index holds them, until `f` returns `Ok(true)` (nothing
    /// is called when the node keeps no such index).
    ///
    /// # Errors
    /// RocksDB's, a key that is not an address and a version, or `f`'s.
    pub fn account_changes_before(
        &self,
        account: &[u8],
        before: u64,
        mut f: impl FnMut(u64) -> Result<bool, SeedFailure>,
    ) -> Result<(), SeedFailure> {
        if !self.has_account_changes || before == 0 {
            return Ok(());
        }
        let from = [account, &(before - 1).to_be_bytes()].concat();
        let iter = self.db.iterator_cf(
            self.family(ACCOUNT_CHANGES)?,
            IteratorMode::From(&from, rocksdb::Direction::Reverse),
        );
        for item in iter {
            let (key, _) = item?;
            let Some(version) = key.strip_prefix(account) else {
                break;
            };
            let version: [u8; 8] = version.try_into().map_err(|_| {
                SeedFailure::NodeLayout("an account change key is not address ‖ version".into())
            })?;
            if f(u64::from_be_bytes(version))? {
                break;
            }
        }
        Ok(())
    }

    /// Whether the node keeps the account change index.
    #[must_use]
    pub const fn has_account_changes(&self) -> bool {
        self.has_account_changes
    }
}
