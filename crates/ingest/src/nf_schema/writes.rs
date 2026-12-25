//! The schema, data and key-value writes a transaction's receipt makes.

use super::*;
use crate::map_writes::{Deletes, MapSource, MapWrite, map_writes};
use crate::partition::{changes_in, written};

/// Key-value stores' entries: a removed substate is a write of no value.
const KV: MapSource = MapSource {
    owner: |node| node.entity_type() == Some(EntityType::InternalKeyValueStore),
    partitions: &[KV_ENTRIES_PARTITION],
    entry: entry_parts,
    deletes: Deletes::Record,
    counted: true,
};

/// What one transaction wrote to key-value stores, in the receipt's order.
///
/// # Errors
/// An entry whose key is not a map key or whose value is not an entry.
pub fn kv_writes(receipt: &LedgerTransactionReceipt) -> Result<Vec<MapWrite>, ChangeError> {
    map_writes(receipt, &KV)
}

/// What one transaction wrote to non-fungible data: (resource, id's SBOR key, payload or
/// `None` when the entry was emptied), in the receipt's order.
///
/// # Errors
/// A data entry whose key is not a map key or whose value is not an entry.
pub fn nf_data_writes(receipt: &LedgerTransactionReceipt) -> Result<Vec<DataWrite>, ChangeError> {
    let mut out = Vec::new();
    let changed = changes_in(
        receipt,
        EntityType::GlobalNonFungibleResourceManager,
        PartitionNumber(65),
    );
    for (resource, entries) in changed {
        for (key, change) in entries {
            let Some(new) = written(change) else { continue };
            let SubstateKey::Map(id) = key else {
                return Err(ChangeError::UndecodableId(*resource));
            };
            let payload =
                entry_payload(new).map_err(|NotAnEntry| ChangeError::UndecodableId(*resource))?;
            out.push((*resource, id.clone(), payload));
        }
    }
    Ok(out)
}

/// The schemas one transaction stored: (node, hash, the schema's SBOR), any node's schema
/// partition.
#[must_use]
pub fn schema_writes(receipt: &LedgerTransactionReceipt) -> Vec<(NodeId, SchemaHash, Vec<u8>)> {
    let mut out = Vec::new();
    for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        let Some(entries) = partitions.get(&PartitionNumber(SCHEMAS_PARTITION)) else {
            continue;
        };
        for (key, change) in entries {
            let (SubstateKey::Map(key), Some(new)) = (key, written(change)) else {
                continue;
            };
            let (Ok(hash), Some(schema)) = (scrypto_decode::<SchemaHash>(key), entry_value(new))
            else {
                continue;
            };
            out.push((*node, hash, schema));
        }
    }
    out
}

/// The types blueprint definitions name, from the packages one transaction wrote: (package,
/// blueprint, type name, its type).
#[must_use]
pub fn blueprint_type_writes(
    receipt: &LedgerTransactionReceipt,
) -> Vec<(NodeId, String, String, ScopedTypeId)> {
    let mut out = Vec::new();
    let changed = changes_in(
        receipt,
        EntityType::GlobalPackage,
        PartitionNumber(BLUEPRINT_DEFINITIONS_PARTITION),
    );
    for (package, entries) in changed {
        for (key, change) in entries {
            let (SubstateKey::Map(key), Some(new)) = (key, written(change)) else {
                continue;
            };
            let Ok(key) = scrypto_decode::<BlueprintVersionKey>(key) else {
                continue;
            };
            for (name, scoped) in blueprint_types(new) {
                out.push((*package, key.blueprint.clone(), name, scoped));
            }
        }
    }
    out
}

/// What `decode` reads in the first field of `partition`, for each node of type `kind` whose
/// first field one transaction wrote.
fn first_fields<T>(
    receipt: &LedgerTransactionReceipt,
    kind: EntityType,
    partition: PartitionNumber,
    decode: fn(&[u8]) -> Option<T>,
) -> Vec<(NodeId, T)> {
    changes_in(receipt, kind, partition)
        .filter_map(|(node, fields)| {
            let new = written(fields.get(&SubstateKey::Field(0))?)?;
            Some((*node, decode(new)?))
        })
        .collect()
}

/// The id types of the non-fungible resources one transaction created.
#[must_use]
pub fn nf_id_type_writes(receipt: &LedgerTransactionReceipt) -> Vec<(NodeId, NonFungibleIdType)> {
    let kind = EntityType::GlobalNonFungibleResourceManager;
    first_fields(receipt, kind, PartitionNumber(64), id_type)
}

/// The key and value types of the key-value stores one transaction created.
#[must_use]
pub fn kv_type_writes(
    receipt: &LedgerTransactionReceipt,
) -> Vec<(NodeId, (GenericSubstitution, GenericSubstitution))> {
    let kind = EntityType::InternalKeyValueStore;
    first_fields(receipt, kind, PartitionNumber(0), kv_types)
}

/// The data types of the non-fungible resources one transaction created.
#[must_use]
pub fn nf_data_type_writes(
    receipt: &LedgerTransactionReceipt,
) -> Vec<(NodeId, GenericSubstitution)> {
    let mut out = Vec::new();
    let changed = changes_in(
        receipt,
        EntityType::GlobalNonFungibleResourceManager,
        PartitionNumber(0),
    );
    for (resource, fields) in changed {
        for change in fields.values() {
            if let Some(found) = written(change).and_then(|new| data_type(new)) {
                out.push((*resource, found));
            }
        }
    }
    out
}
