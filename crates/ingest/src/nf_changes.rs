//! Non-fungible balance changes per global entity and resource, as the node's LTS stream gives
//! them (`non_fungible_entity_balance_changes`): the ids each owner gained and lost.

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::{Ancestry, ChangeError};

/// A non-fungible vault's index of the ids it holds (its first collection).
const ID_INDEX_PARTITION: PartitionNumber = PartitionNumber(65);

/// One owner's non-fungible change of one resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonFungibleChange {
    pub entity: NodeId,
    pub resource: NodeId,
    pub added: Vec<NonFungibleLocalId>,
    pub removed: Vec<NonFungibleLocalId>,
}

fn local_id(vault: &NodeId, key: &SubstateKey) -> Result<NonFungibleLocalId, ChangeError> {
    let SubstateKey::Map(bytes) = key else {
        return Err(ChangeError::UndecodableId(*vault));
    };
    scrypto_decode(bytes).map_err(|_| ChangeError::UndecodableId(*vault))
}

/// The ids every global owner gained and lost per resource in one transaction; an id that both
/// arrived and left within the same owner and resource cancels out, and empty changes are left
/// out.
///
/// # Errors
/// A vault whose owner or resource is not known, or an id key that does not decode.
pub fn non_fungible_changes(
    receipt: &LedgerTransactionReceipt,
    ancestry: &Ancestry,
) -> Result<Vec<NonFungibleChange>, ChangeError> {
    let mut by_owner: IndexMap<
        (NodeId, NodeId),
        (IndexSet<NonFungibleLocalId>, IndexSet<NonFungibleLocalId>),
    > = index_map_new();
    for (vault, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if vault.entity_type() != Some(EntityType::InternalNonFungibleVault) {
            continue;
        }
        let Some(ids) = partitions.get(&ID_INDEX_PARTITION) else {
            continue;
        };
        let owner = ancestry
            .global_root(vault)
            .ok_or(ChangeError::UnknownOwner(*vault))?;
        let resource = ancestry
            .resource_of(vault)
            .ok_or(ChangeError::UnknownResource(*vault))?;
        let (added, removed) = by_owner.entry((owner, resource)).or_default();
        for (key, change) in ids {
            let id = local_id(vault, key)?;
            match change {
                SubstateChangeAction::Create { .. } => {
                    if !removed.swap_remove(&id) {
                        added.insert(id);
                    }
                }
                SubstateChangeAction::Delete { .. } => {
                    if !added.swap_remove(&id) {
                        removed.insert(id);
                    }
                }
                SubstateChangeAction::Update { .. } => {}
            }
        }
    }
    Ok(by_owner
        .into_iter()
        .filter(|(_, (added, removed))| !added.is_empty() || !removed.is_empty())
        .map(|((entity, resource), (added, removed))| NonFungibleChange {
            entity,
            resource,
            added: added.into_iter().collect(),
            removed: removed.into_iter().collect(),
        })
        .collect())
}

#[cfg(test)]
#[path = "nf_changes_tests.rs"]
mod tests;
