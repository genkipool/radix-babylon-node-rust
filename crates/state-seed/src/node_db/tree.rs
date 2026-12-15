//! Leaf lookups in the node's state tree, through a cache of its nodes.

use super::*;

/// Tree nodes kept in [`NodeDb`]'s cache at most.
const TREE_CACHE: usize = 65_536;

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
