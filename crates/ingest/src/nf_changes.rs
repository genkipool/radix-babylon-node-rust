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

/// An id index key: its bytes as stored (the id's SBOR) and the id.
fn local_id<'k>(
    vault: &NodeId,
    key: &'k SubstateKey,
) -> Result<(&'k [u8], NonFungibleLocalId), ChangeError> {
    let SubstateKey::Map(bytes) = key else {
        return Err(ChangeError::UndecodableId(*vault));
    };
    let id = scrypto_decode(bytes).map_err(|_| ChangeError::UndecodableId(*vault))?;
    Ok((bytes, id))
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
            let (_, id) = local_id(vault, key)?;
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

/// An id entering (`deposited`) or leaving a non-fungible vault: a key of its id index created
/// or deleted. `key` is the key as stored (the id's SBOR).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultIdChange {
    pub vault: NodeId,
    pub key: Vec<u8>,
    pub id: NonFungibleLocalId,
    pub deposited: bool,
}

/// Every id that entered or left a non-fungible vault in one transaction, in the receipt's
/// order: the order the Gateway first sees a vault's ids in, which breaks its ties of
/// first-seen version.
///
/// # Errors
/// An id key that does not decode.
pub fn vault_id_changes(
    receipt: &LedgerTransactionReceipt,
) -> Result<Vec<VaultIdChange>, ChangeError> {
    let mut out = Vec::new();
    for (vault, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if vault.entity_type() != Some(EntityType::InternalNonFungibleVault) {
            continue;
        }
        let Some(ids) = partitions.get(&ID_INDEX_PARTITION) else {
            continue;
        };
        for (key, change) in ids {
            let deposited = match change {
                SubstateChangeAction::Create { .. } => true,
                SubstateChangeAction::Delete { .. } => false,
                SubstateChangeAction::Update { .. } => continue,
            };
            let (bytes, id) = local_id(vault, key)?;
            out.push(VaultIdChange {
                vault: *vault,
                key: bytes.to_vec(),
                id,
                deposited,
            });
        }
    }
    Ok(out)
}

/// A non-fungible resource's data (its first collection): one key-value entry per id, which a
/// burn empties and locks for good (radix-engine `NonFungibleResourceManagerBlueprint::burn`).
const DATA_PARTITION: PartitionNumber = PartitionNumber(65);

/// A key-value entry substate (`KeyValueEntrySubstate::V1`), mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum KeyValueEntry {
    V1(KeyValueEntryV1),
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct KeyValueEntryV1 {
    value: Option<ScryptoValue>,
    lock_status: EntryLock,
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum EntryLock {
    Unlocked,
    Locked,
}

/// Whether a non-fungible data entry, as stored, is a burned id's tombstone: no value, locked.
#[must_use]
pub fn is_burned_entry(bytes: &[u8]) -> bool {
    matches!(
        scrypto_decode::<KeyValueEntry>(bytes),
        Ok(KeyValueEntry::V1(KeyValueEntryV1 {
            value: None,
            lock_status: EntryLock::Locked,
        }))
    )
}

/// The ids one transaction burned: (resource, the id's SBOR key), in the receipt's order.
///
/// # Errors
/// A data entry whose key is not a map key.
pub fn burned_ids(
    receipt: &LedgerTransactionReceipt,
) -> Result<Vec<(NodeId, Vec<u8>)>, ChangeError> {
    let mut out = Vec::new();
    for (resource, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
            continue;
        }
        let Some(entries) = partitions.get(&DATA_PARTITION) else {
            continue;
        };
        for (key, change) in entries {
            let new = match change {
                SubstateChangeAction::Create { new } | SubstateChangeAction::Update { new, .. } => {
                    new
                }
                SubstateChangeAction::Delete { .. } => continue,
            };
            if !is_burned_entry(new) {
                continue;
            }
            let SubstateKey::Map(bytes) = key else {
                return Err(ChangeError::UndecodableId(*resource));
            };
            out.push((*resource, bytes.clone()));
        }
    }
    Ok(out)
}

/// The ids one transaction minted: (resource, the id's SBOR key), in the receipt's order. A
/// mint creates the id's data entry in the resource's data partition, and nothing else does
/// (a burned id keeps its locked entry, so it is never minted again); an id minted and burned
/// at once counts, as the Gateway keeps its definition.
///
/// # Errors
/// A data entry whose key is not a map key.
pub fn minted_ids(
    receipt: &LedgerTransactionReceipt,
) -> Result<Vec<(NodeId, Vec<u8>)>, ChangeError> {
    let mut out = Vec::new();
    for (resource, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
            continue;
        }
        let Some(entries) = partitions.get(&DATA_PARTITION) else {
            continue;
        };
        for (key, change) in entries {
            if !matches!(change, SubstateChangeAction::Create { .. }) {
                continue;
            }
            let SubstateKey::Map(bytes) = key else {
                return Err(ChangeError::UndecodableId(*resource));
            };
            out.push((*resource, bytes.clone()));
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "nf_changes_tests.rs"]
mod tests;
