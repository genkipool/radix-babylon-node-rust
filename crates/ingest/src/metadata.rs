//! Metadata entries: the metadata module's partition of every global entity, a key-value
//! collection keyed by the entry's name (a `String`), each value a single-versioned
//! `MetadataValue` (`VersionedMetadataEntry::V1`).
//!
//! The Gateway's `EntityMetadataProcessor` is the rule: it sees upserted metadata substates
//! only (a substate deleted outright is not a metadata write to it), keeps the value without
//! its version wrapper, a write without a value as a deletion, and counts the entries holding
//! a value from the previous value the receipt carries.

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::ChangeError;
use crate::nf_schema::{NotAnEntry, entry_parts};

/// The metadata module's partition (`METADATA_BASE_PARTITION`).
pub const METADATA_PARTITION: u8 = 2;

/// One write to an entity's metadata entry, from a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataWrite {
    pub entity: NodeId,
    /// The entry's key as stored: its name's SBOR (with its prefix).
    pub key: Vec<u8>,
    /// The `MetadataValue` after the write (SBOR with its prefix, the version wrapper taken
    /// off); `None` when the entry was removed.
    pub value: Option<Vec<u8>>,
    pub locked: bool,
    /// The entry's substate was created by this write.
    pub created: bool,
    /// The change in the entity's count of entries holding a value: -1, 0 or 1.
    pub delta: i8,
}

/// A stored metadata entry's value without its version wrapper: the `MetadataValue` SBOR.
///
/// # Errors
/// [`NotAnEntry`] for a payload that is not a single-versioned value (version 1, one field).
pub fn unversioned(payload: &[u8]) -> Result<Vec<u8>, NotAnEntry> {
    match scrypto_decode::<ScryptoValue>(payload).map_err(|_| NotAnEntry)? {
        ScryptoValue::Enum {
            discriminator: 0,
            fields,
        } if fields.len() == 1 => {
            let inner = fields.into_iter().next().ok_or(NotAnEntry)?;
            scrypto_encode(&inner).map_err(|_| NotAnEntry)
        }
        _ => Err(NotAnEntry),
    }
}

/// A stored metadata entry (a key-value entry substate): its `MetadataValue` SBOR (`None` when
/// removed) and whether it is locked.
///
/// # Errors
/// [`NotAnEntry`] for what is not such an entry.
pub fn metadata_entry(entry: &[u8]) -> Result<(Option<Vec<u8>>, bool), NotAnEntry> {
    let (payload, locked) = entry_parts(entry)?;
    let value = payload.as_deref().map(unversioned).transpose()?;
    Ok((value, locked))
}

/// A metadata entry's name, from its key as stored.
#[must_use]
pub fn metadata_key_name(key: &[u8]) -> Option<String> {
    scrypto_decode::<String>(key).ok()
}

/// What one transaction wrote to metadata entries, in the receipt's order. Deletions of a
/// whole substate are left out, as the Gateway leaves them out.
///
/// # Errors
/// An entry whose key is not a map key, or whose value is not a metadata entry.
pub fn metadata_writes(
    receipt: &LedgerTransactionReceipt,
) -> Result<Vec<MetadataWrite>, ChangeError> {
    let mut out = Vec::new();
    for (entity, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if !entity.is_global() {
            continue;
        }
        let Some(entries) = partitions.get(&PartitionNumber(METADATA_PARTITION)) else {
            continue;
        };
        let bad = || ChangeError::UndecodableId(*entity);
        for (key, change) in entries {
            let SubstateKey::Map(key) = key else {
                return Err(bad());
            };
            let (new, previous) = match change {
                SubstateChangeAction::Create { new } => (new, None),
                SubstateChangeAction::Update { new, previous } => (new, Some(previous)),
                SubstateChangeAction::Delete { .. } => continue,
            };
            let (value, locked) = metadata_entry(new).map_err(|_| bad())?;
            let held_before = match previous {
                None => false,
                Some(previous) => metadata_entry(previous).map_err(|_| bad())?.0.is_some(),
            };
            out.push(MetadataWrite {
                entity: *entity,
                key: key.clone(),
                delta: i8::from(value.is_some()) - i8::from(held_before),
                value,
                locked,
                created: previous.is_none(),
            });
        }
    }
    Ok(out)
}

/// The global entities one transaction created: those whose `TypeInfo` (field 0 of partition
/// 0, written once when an entity is made) it creates, in the receipt's order.
#[must_use]
pub fn global_entities_created(receipt: &LedgerTransactionReceipt) -> Vec<NodeId> {
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .iter()
        .filter(|(node, _)| node.is_global())
        .filter(|(_, partitions)| {
            partitions
                .get(&PartitionNumber(0))
                .and_then(|fields| fields.get(&SubstateKey::Field(0)))
                .is_some_and(|change| matches!(change, SubstateChangeAction::Create { .. }))
        })
        .map(|(node, _)| *node)
        .collect()
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod tests;
