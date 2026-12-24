//! The ancestry links read back from the indexer's own `parent` and `vault_resource` tables.

use radix_common::prelude::{NodeId, PartitionNumber};
use radixd_index_store::{Store, StoreError, Table, decode_parent};
use radixd_ingest::Parent;

/// Why a row does not read.
#[derive(Debug)]
pub enum RowError {
    /// The store failed to read it.
    Store(StoreError),
    /// Its bytes are not the table's layout.
    Malformed,
}

impl From<StoreError> for RowError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

pub(crate) fn node_id(bytes: &[u8]) -> Option<NodeId> {
    bytes.try_into().ok().map(NodeId)
}

pub(crate) fn parent_row(value: &[u8]) -> Option<Parent> {
    let (node, partition) = decode_parent(value)?;
    Some(Parent {
        node: NodeId(node),
        partition: PartitionNumber(partition),
    })
}

/// A node's direct owner as the `parent` table holds it; `None` without a row.
///
/// # Errors
/// [`RowError`].
pub fn stored_parent(store: &Store, node: &NodeId) -> Result<Option<Parent>, RowError> {
    store
        .lookup(Table::Parent, node.as_bytes())?
        .map(|row| parent_row(&row).ok_or(RowError::Malformed))
        .transpose()
}

/// The links of a store, for an [`radixd_ingest::Ancestry`] to read what it does not hold.
#[derive(Debug)]
pub struct StoreLookup(pub std::sync::Arc<Store>);

impl radixd_ingest::AncestryLookup for StoreLookup {
    fn stored_parent(&self, node: &NodeId) -> Option<Parent> {
        // A read error looks like an unknown link: indexing then stops with UnknownOwner.
        stored_parent(&self.0, node).ok()?
    }

    fn stored_resource(&self, vault: &NodeId) -> Option<NodeId> {
        node_id(
            &self
                .0
                .lookup(Table::VaultResource, vault.as_bytes())
                .ok()??,
        )
    }
}
