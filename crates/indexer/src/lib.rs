//! The indexer's rules: a stretch of verified receipts becomes one [`Batch`] of absolute writes.
//! The ancestry it learns is written too, so the tables alone are enough to carry on.

mod pipeline;

pub use pipeline::{
    Fed, Pipeline, PipelineError, ledger_round, round_at, rounds_known_from, seed_end,
};

use radix_common::prelude::*;
use radixd_index_store::{
    Batch, CREATION_ORDER_UNKNOWN, Table, entity_vault_value, vault_balance_value,
};
use radixd_ingest::{
    Ancestry, AncestryError, ChangeError, FeeError, entity_changes, fee_paid,
    fungible_vault_changes, non_fungible_changes, tip_paid, vault_creation_order,
};
use radixd_ledger_types::LedgerTransactionReceipt;

/// Why a stretch cannot be indexed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexError {
    Ancestry(u64, AncestryError),
    Changes(u64, ChangeError),
    Fee(u64, FeeError),
    /// Receipts out of order or with a hole.
    NotConsecutive {
        expected: u64,
        got: u64,
    },
    /// Nothing to index.
    Empty,
}

fn attos(amount: Decimal) -> [u8; 24] {
    amount.attos().to_le_bytes()
}

fn entity_tx_key(entity: &NodeId, version: u64) -> Vec<u8> {
    [entity.as_bytes(), &version.to_be_bytes()].concat()
}

/// The writes of one transaction.
fn index_one(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    ancestry: &mut Ancestry,
) -> Result<(), IndexError> {
    let learned = ancestry
        .learn_from(receipt)
        .map_err(|e| IndexError::Ancestry(version, e))?;
    for (child, parent) in learned.parents {
        let value = [parent.node.as_bytes(), &[parent.partition.0]].concat();
        batch.put(Table::Parent, child.as_bytes().to_vec(), value);
    }
    for (vault, resource) in learned.resources {
        batch.put(
            Table::VaultResource,
            vault.as_bytes().to_vec(),
            resource.as_bytes().to_vec(),
        );
    }
    let fee = fee_paid(receipt).map_err(|e| IndexError::Fee(version, e))?;
    if !fee.is_zero() {
        let tip = tip_paid(receipt).map_err(|e| IndexError::Fee(version, e))?;
        batch.put(
            Table::TxFee,
            version.to_be_bytes().to_vec(),
            [attos(fee), attos(tip)].concat(),
        );
    }
    let vaults = fungible_vault_changes(receipt)
        .map_err(|e| IndexError::Changes(version, ChangeError::Balance(e)))?;
    let creation_order = vault_creation_order(receipt)
        .map_err(|e| IndexError::Changes(version, ChangeError::Balance(e)))?;
    for (vault, change) in vaults {
        match change.new {
            Some(amount) => batch.put(
                Table::VaultBalance,
                vault.as_bytes().to_vec(),
                vault_balance_value(attos(amount), version),
            ),
            None => batch.delete(Table::VaultBalance, vault.as_bytes().to_vec()),
        }
        if change.previous.is_none() {
            let owner = ancestry.global_root(&vault).ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownOwner(vault),
            ))?;
            let resource = ancestry.resource_of(&vault).ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownResource(vault),
            ))?;
            batch.put(
                Table::EntityVault,
                [owner.as_bytes(), resource.as_bytes(), vault.as_bytes()].concat(),
                entity_vault_value(
                    version,
                    creation_order
                        .get(&vault)
                        .copied()
                        .unwrap_or(CREATION_ORDER_UNKNOWN),
                ),
            );
        }
    }
    let mut touched: IndexSet<NodeId> = index_set_new();
    for c in entity_changes(receipt, ancestry).map_err(|e| IndexError::Changes(version, e))? {
        touched.insert(c.entity);
    }
    for c in non_fungible_changes(receipt, ancestry).map_err(|e| IndexError::Changes(version, e))? {
        touched.insert(c.entity);
    }
    for entity in touched {
        batch.put(Table::EntityTx, entity_tx_key(&entity, version), Vec::new());
    }
    Ok(())
}

/// One batch for consecutive transactions `(state version, receipt)`.
///
/// # Errors
/// Any of [`IndexError`]; the ancestry may then hold links of the failed stretch, so the
/// caller drops it and reloads.
pub fn stretch_batch(
    receipts: &[(u64, LedgerTransactionReceipt)],
    ancestry: &mut Ancestry,
) -> Result<Batch, IndexError> {
    let (Some((first, _)), Some((last, _))) = (receipts.first(), receipts.last()) else {
        return Err(IndexError::Empty);
    };
    let mut batch = Batch::new(*first, *last);
    for (expected, (version, receipt)) in (*first..).zip(receipts) {
        if *version != expected {
            return Err(IndexError::NotConsecutive {
                expected,
                got: *version,
            });
        }
        index_one(&mut batch, *version, receipt, ancestry)?;
    }
    Ok(batch)
}

fn node_id(bytes: &[u8]) -> Option<NodeId> {
    bytes.try_into().ok().map(NodeId)
}

fn parent_row(value: &[u8]) -> Option<radixd_ingest::Parent> {
    let (partition, parent) = value.split_last()?;
    Some(radixd_ingest::Parent {
        node: node_id(parent)?,
        partition: PartitionNumber(*partition),
    })
}

/// The ancestry links read back from the indexer's own `parent` and `vault_resource` tables.
#[derive(Debug)]
pub struct StoreLookup(pub std::rc::Rc<radixd_index_store::Store>);

impl radixd_ingest::AncestryLookup for StoreLookup {
    fn stored_parent(&self, node: &NodeId) -> Option<radixd_ingest::Parent> {
        // A read error looks like an unknown link: indexing then stops with UnknownOwner.
        parent_row(&self.0.lookup(Table::Parent, node.as_bytes()).ok()??)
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

/// An ancestry that reads older links from `store`, holding at most `cap` of each kind in memory
/// besides those learned since the last commit.
#[must_use]
pub fn store_backed_ancestry(
    store: std::rc::Rc<radixd_index_store::Store>,
    cap: usize,
) -> Ancestry {
    Ancestry::backed_by(std::rc::Rc::new(StoreLookup(store)), cap)
}

/// Indexes a stretch and commits it; the ancestry then lets go of what it learned, or forgets it
/// if the stretch failed.
///
/// # Errors
/// The stretch's or the store's.
pub fn index_and_commit(
    store: &radixd_index_store::Store,
    receipts: &[(u64, LedgerTransactionReceipt)],
    ancestry: &mut Ancestry,
) -> Result<radixd_index_store::Applied, CommitError> {
    let result = stretch_batch(receipts, ancestry)
        .map_err(CommitError::Index)
        .and_then(|batch| store.commit(&batch).map_err(CommitError::Store));
    if result.is_ok() {
        ancestry.committed();
    } else {
        ancestry.discard();
    }
    result
}

/// Why [`index_and_commit`] failed.
#[derive(Debug)]
pub enum CommitError {
    Index(IndexError),
    Store(radixd_index_store::StoreError),
}

/// The ancestry as the tables hold it, all in memory (small ledgers and tests; mainnet uses
/// [`store_backed_ancestry`]).
///
/// # Errors
/// The store's, or a row that is not a node id and partition.
pub fn restore_ancestry(
    store: &radixd_index_store::Store,
) -> Result<Ancestry, radixd_index_store::StoreError> {
    let bad = || radixd_index_store::StoreError::Rocks("malformed ancestry row".into());
    let mut ancestry = Ancestry::default();
    for (key, value) in store.scan_prefix(Table::Parent, b"")? {
        let (Some(child), Some(parent)) = (node_id(&key), parent_row(&value)) else {
            return Err(bad());
        };
        ancestry.restore_parent(child, parent);
    }
    for (key, value) in store.scan_prefix(Table::VaultResource, b"")? {
        let (Some(vault), Some(resource)) = (node_id(&key), node_id(&value)) else {
            return Err(bad());
        };
        ancestry.restore_resource(vault, resource);
    }
    Ok(ancestry)
}

#[cfg(test)]
mod tests {
    use radixd_ledger_types::{
        ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    };

    use super::*;

    fn empty_receipt() -> LedgerTransactionReceipt {
        LedgerTransactionReceipt {
            outcome: LedgerTransactionOutcome::Success,
            state_changes: LedgerStateChanges {
                partition_level_changes: ByPartition {
                    by_node_id: index_map_new(),
                },
                substate_level_changes: BySubstate {
                    by_node_id: index_map_new(),
                },
            },
            application_events: vec![],
        }
    }

    #[test]
    fn nothing_or_a_hole_is_refused() {
        let mut a = Ancestry::default();
        assert_eq!(stretch_batch(&[], &mut a), Err(IndexError::Empty));
        let r = empty_receipt();
        let holes = [(5, r.clone()), (7, r)];
        assert_eq!(
            stretch_batch(&holes, &mut a),
            Err(IndexError::NotConsecutive {
                expected: 6,
                got: 7
            })
        );
    }

    #[test]
    fn a_quiet_stretch_moves_the_cursor_and_writes_nothing_else() {
        let r = empty_receipt();
        let b = stretch_batch(&[(10, r.clone()), (11, r)], &mut Ancestry::default()).unwrap();
        assert_eq!((b.first(), b.last(), b.len()), (10, 11, 0));
    }
}
