//! The walks readers of a receipt start with: one partition's changes for the nodes of one kind,
//! a package's map entries in the Gateway's order, and one vault's balance.

use std::ops::RangeInclusive;

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

/// The changes to `partition` of every node of type `kind`, in the receipt's order; a node whose
/// partition did not change is left out.
pub(crate) fn changes_in(
    receipt: &LedgerTransactionReceipt,
    kind: EntityType,
    partition: PartitionNumber,
) -> impl Iterator<Item = (&NodeId, &IndexMap<SubstateKey, SubstateChangeAction>)> {
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .iter()
        .filter(move |(node, _)| node.entity_type() == Some(kind))
        .filter_map(move |(node, partitions)| Some((node, partitions.get(&partition)?)))
}

/// The written value of a create or an update; `None` for a delete.
pub(crate) fn written(change: &SubstateChangeAction) -> Option<&Vec<u8>> {
    match change {
        SubstateChangeAction::Create { new } | SubstateChangeAction::Update { new, .. } => {
            Some(new)
        }
        SubstateChangeAction::Delete { .. } => None,
    }
}

/// The Core API's list a change is in; the Gateway visits them in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
    Created,
    Updated,
    Deleted,
}

impl Pass {
    pub(crate) const fn of(change: &SubstateChangeAction) -> Self {
        match change {
            SubstateChangeAction::Create { .. } => Self::Created,
            SubstateChangeAction::Update { .. } => Self::Updated,
            SubstateChangeAction::Delete { .. } => Self::Deleted,
        }
    }
}

/// The map entries of packages changed in `partitions`, as the Gateway's processors meet them:
/// every created one, then the updated, then the deleted, each list in the receipt's order.
pub(crate) fn package_entries(
    receipt: &LedgerTransactionReceipt,
    partitions: RangeInclusive<u8>,
) -> impl Iterator<Item = (&NodeId, &Vec<u8>, Pass)> {
    let mut found = Vec::new();
    for (node, changed) in &receipt.state_changes.substate_level_changes.by_node_id {
        if node.entity_type() != Some(EntityType::GlobalPackage) {
            continue;
        }
        for (partition, entries) in changed {
            if !partitions.contains(&partition.0) {
                continue;
            }
            for (key, change) in entries {
                if let SubstateKey::Map(key) = key {
                    found.push((node, key, Pass::of(change)));
                }
            }
        }
    }
    [Pass::Created, Pass::Updated, Pass::Deleted]
        .into_iter()
        .flat_map(move |pass| {
            let of_pass = found.iter().copied().filter(move |(_, _, p)| *p == pass);
            of_pass.collect::<Vec<_>>()
        })
}

/// A vault's balance: field 0 of its main partition.
const VAULT_MAIN_PARTITION: PartitionNumber = PartitionNumber(64);

/// Whether one node's changes write a vault's balance (created or updated), what the Gateway
/// counts as the balance being updated. A rewrite with an unchanged value is not in a receipt,
/// though the state tree's leaf counts it.
fn writes_balance(
    partitions: &IndexMap<PartitionNumber, IndexMap<SubstateKey, SubstateChangeAction>>,
) -> bool {
    partitions
        .get(&VAULT_MAIN_PARTITION)
        .and_then(|fields| fields.get(&SubstateKey::Field(0)))
        .is_some_and(|change| written(change).is_some())
}

/// Whether a receipt creates or updates `vault`'s balance.
#[must_use]
pub fn vault_balance_written(receipt: &LedgerTransactionReceipt, vault: &NodeId) -> bool {
    let changes = &receipt.state_changes.substate_level_changes.by_node_id;
    changes.get(vault).is_some_and(writes_balance)
}

/// The vaults whose balance a transaction created or updated, in the receipt's order.
#[must_use]
pub fn vault_balance_writes(receipt: &LedgerTransactionReceipt) -> Vec<NodeId> {
    let changes = &receipt.state_changes.substate_level_changes.by_node_id;
    changes
        .iter()
        .filter(|(node, partitions)| {
            matches!(
                node.entity_type(),
                Some(EntityType::InternalFungibleVault | EntityType::InternalNonFungibleVault)
            ) && writes_balance(partitions)
        })
        .map(|(node, _)| *node)
        .collect()
}
