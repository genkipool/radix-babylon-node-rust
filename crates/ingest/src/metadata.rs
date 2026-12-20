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
use crate::map_writes::{Deletes, MapSource, MapWrite, map_writes};
use crate::nf_schema::{NotAnEntry, entry_parts};

/// The metadata module's partition (`METADATA_BASE_PARTITION`).
pub const METADATA_PARTITION: u8 = 2;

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

/// Global entities' metadata entries: a removed substate is not a write (the Gateway leaves it
/// out).
const METADATA: MapSource = MapSource {
    owner: NodeId::is_global,
    partitions: &[METADATA_PARTITION],
    entry: metadata_entry,
    deletes: Deletes::Skip,
    counted: true,
};

/// What one transaction wrote to metadata entries, in the receipt's order: each value is the
/// `MetadataValue` without its version wrapper. Deletions of a whole substate are left out, as
/// the Gateway leaves them out.
///
/// # Errors
/// An entry whose key is not a map key, or whose value is not a metadata entry.
pub fn metadata_writes(receipt: &LedgerTransactionReceipt) -> Result<Vec<MapWrite>, ChangeError> {
    map_writes(receipt, &METADATA)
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
