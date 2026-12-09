//! Where a non-fungible resource's data schema is, and the substates that hold it. The engine
//! stores the data's type as the first generic substitution of the resource's `TypeInfo`:
//! - `Local(ScopedTypeId(hash, type))`: the schema is in the resource's own schema partition,
//!   keyed by its hash;
//! - `Remote(BlueprintTypeIdentifier)`: the type is named in a package blueprint's interface,
//!   whose definition gives the `ScopedTypeId`; the schema is then in the package's schema
//!   partition.
//!
//! The functions here only decode substate values the caller has read (from a node's database
//! or a receipt), so they run the same at seed time and while following the ledger.

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::{BlueprintDefinition, BlueprintVersionKey};
use radix_engine_interface::types::{KeyValueStoreInfo, ObjectInfo};
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::ChangeError;

/// A node's schema partition (the engine's `SCHEMAS_PARTITION`).
pub const SCHEMAS_PARTITION: u8 = 1;

/// A package's blueprint definitions: the first key-value collection after its fields.
pub const BLUEPRINT_DEFINITIONS_PARTITION: u8 = 65;

/// radix-engine's `TypeInfoSubstate`, mirrored so it decodes the same; only `Object` is read.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum TypeInfoSubstate {
    Object(ObjectInfo),
    KeyValueStore(KeyValueStoreInfo),
    GlobalAddressReservation(ScryptoValue),
    GlobalAddressPhantom(ScryptoValue),
}

/// The data type of a non-fungible resource, from its `TypeInfo`: `None` when the substate is
/// not an object's or names no generic substitution.
#[must_use]
pub fn data_type(type_info: &[u8]) -> Option<GenericSubstitution> {
    match scrypto_decode::<TypeInfoSubstate>(type_info).ok()? {
        TypeInfoSubstate::Object(info) => {
            info.blueprint_info.generic_substitutions.into_iter().next()
        }
        _ => None,
    }
}

/// A key-value store's key and value types, from its `TypeInfo`: `None` when the substate is
/// not a key-value store's.
#[must_use]
pub fn kv_types(type_info: &[u8]) -> Option<(GenericSubstitution, GenericSubstitution)> {
    match scrypto_decode::<TypeInfoSubstate>(type_info).ok()? {
        TypeInfoSubstate::KeyValueStore(info) => Some((
            info.generic_substitutions.key_generic_substitution,
            info.generic_substitutions.value_generic_substitution,
        )),
        _ => None,
    }
}

/// The map key a schema is stored under in a schema partition.
#[must_use]
pub fn schema_key(hash: &SchemaHash) -> Vec<u8> {
    scrypto_encode(hash).unwrap_or_default()
}

/// The map key a blueprint's (default version) definition is stored under in a package.
#[must_use]
pub fn blueprint_definition_key(blueprint: &str) -> Vec<u8> {
    scrypto_encode(&BlueprintVersionKey::new_default(blueprint)).unwrap_or_default()
}

/// The value inside a key-value entry substate (`V1 { value: Option<V>, lock_status }`), as SBOR
/// of its own; `None` when the entry is empty or does not decode.
#[must_use]
pub fn entry_value(entry: &[u8]) -> Option<Vec<u8>> {
    let ScryptoValue::Enum {
        discriminator: 0,
        fields,
    } = scrypto_decode::<ScryptoValue>(entry).ok()?
    else {
        return None;
    };
    let ScryptoValue::Tuple { fields } = fields.into_iter().next()? else {
        return None;
    };
    let ScryptoValue::Enum {
        discriminator: 1,
        fields: some,
    } = fields.into_iter().next()?
    else {
        return None;
    };
    scrypto_encode(&some.into_iter().next()?).ok()
}

/// The schema a schema partition's entry holds.
#[must_use]
pub fn schema_entry(entry: &[u8]) -> Option<VersionedScryptoSchema> {
    scrypto_decode(&entry_value(entry)?).ok()
}

/// The type a blueprint definition entry's interface names `type_name`.
#[must_use]
pub fn blueprint_type(entry: &[u8], type_name: &str) -> Option<ScopedTypeId> {
    // The definition is versioned: `V1(BlueprintDefinition)`.
    blueprint_definition(entry)?
        .interface
        .types
        .get(type_name)
        .copied()
}

/// Bytes that are not a key-value entry substate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAnEntry;

/// A write to an id's data: (resource, the id's SBOR key, its payload or `None` when emptied).
pub type DataWrite = (NodeId, Vec<u8>, Option<Vec<u8>>);

/// A data entry's value as the Gateway keeps it: `Some(payload)` (SBOR with its prefix), or
/// `None` when the entry holds nothing (burned or removed).
///
/// # Errors
/// [`NotAnEntry`].
pub fn entry_payload(entry: &[u8]) -> Result<Option<Vec<u8>>, NotAnEntry> {
    let ScryptoValue::Enum {
        discriminator: 0,
        fields,
    } = scrypto_decode::<ScryptoValue>(entry).map_err(|_| NotAnEntry)?
    else {
        return Err(NotAnEntry);
    };
    let Some(ScryptoValue::Tuple { fields }) = fields.into_iter().next() else {
        return Err(NotAnEntry);
    };
    match fields.into_iter().next() {
        Some(ScryptoValue::Enum {
            discriminator: 0, ..
        }) => Ok(None),
        Some(ScryptoValue::Enum {
            discriminator: 1,
            fields,
        }) => {
            let value = fields.into_iter().next().ok_or(NotAnEntry)?;
            scrypto_encode(&value).map(Some).map_err(|_| NotAnEntry)
        }
        _ => Err(NotAnEntry),
    }
}

/// The written value of a create or an update; `None` for a delete.
fn written(change: &SubstateChangeAction) -> Option<&Vec<u8>> {
    match change {
        SubstateChangeAction::Create { new } | SubstateChangeAction::Update { new, .. } => {
            Some(new)
        }
        SubstateChangeAction::Delete { .. } => None,
    }
}

/// What one transaction wrote to non-fungible data: (resource, id's SBOR key, payload or
/// `None` when the entry was emptied), in the receipt's order.
///
/// # Errors
/// A data entry whose key is not a map key or whose value is not an entry.
pub fn nf_data_writes(receipt: &LedgerTransactionReceipt) -> Result<Vec<DataWrite>, ChangeError> {
    let mut out = Vec::new();
    for (resource, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
            continue;
        }
        let Some(entries) = partitions.get(&PartitionNumber(65)) else {
            continue;
        };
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
    for (package, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if package.entity_type() != Some(EntityType::GlobalPackage) {
            continue;
        }
        let Some(entries) = partitions.get(&PartitionNumber(BLUEPRINT_DEFINITIONS_PARTITION))
        else {
            continue;
        };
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

/// Every type a blueprint definition entry's interface names.
#[must_use]
pub fn blueprint_types(entry: &[u8]) -> Vec<(String, ScopedTypeId)> {
    blueprint_definition(entry)
        .map(|d| d.interface.types.into_iter().collect())
        .unwrap_or_default()
}

fn blueprint_definition(entry: &[u8]) -> Option<BlueprintDefinition> {
    let ScryptoValue::Enum {
        discriminator: 0,
        fields,
    } = scrypto_decode::<ScryptoValue>(&entry_value(entry)?).ok()?
    else {
        return None;
    };
    scrypto_decode(&scrypto_encode(fields.first()?).ok()?).ok()
}

/// A non-fungible resource's id type, from its main field 0
/// (`FieldSubstate::V1 { payload: V1(NonFungibleIdType), lock }`).
#[must_use]
pub fn id_type(field: &[u8]) -> Option<NonFungibleIdType> {
    let first = |value: ScryptoValue| match value {
        ScryptoValue::Enum {
            discriminator: 0,
            fields,
        } => fields.into_iter().next(),
        _ => None,
    };
    let ScryptoValue::Tuple { fields } = first(scrypto_decode(field).ok()?)? else {
        return None;
    };
    let ScryptoValue::Enum {
        discriminator,
        fields,
    } = first(fields.into_iter().next()?)?
    else {
        return None;
    };
    if !fields.is_empty() {
        return None;
    }
    match discriminator {
        0 => Some(NonFungibleIdType::String),
        1 => Some(NonFungibleIdType::Integer),
        2 => Some(NonFungibleIdType::Bytes),
        3 => Some(NonFungibleIdType::RUID),
        _ => None,
    }
}

/// The id types of the non-fungible resources one transaction created.
#[must_use]
pub fn nf_id_type_writes(receipt: &LedgerTransactionReceipt) -> Vec<(NodeId, NonFungibleIdType)> {
    let mut out = Vec::new();
    for (resource, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
            continue;
        }
        let Some(change) = partitions
            .get(&PartitionNumber(64))
            .and_then(|fields| fields.get(&SubstateKey::Field(0)))
        else {
            continue;
        };
        if let Some(found) = written(change).and_then(|new| id_type(new)) {
            out.push((*resource, found));
        }
    }
    out
}

/// The data types of the non-fungible resources one transaction created.
#[must_use]
pub fn nf_data_type_writes(
    receipt: &LedgerTransactionReceipt,
) -> Vec<(NodeId, GenericSubstitution)> {
    let mut out = Vec::new();
    for (resource, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
            continue;
        }
        let Some(fields) = partitions.get(&PartitionNumber(0)) else {
            continue;
        };
        for change in fields.values() {
            if let Some(found) = written(change).and_then(|new| data_type(new)) {
                out.push((*resource, found));
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "nf_schema_tests.rs"]
mod tests;
