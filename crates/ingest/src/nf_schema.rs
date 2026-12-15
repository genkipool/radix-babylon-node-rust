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

mod writes;

pub use writes::{
    KvWrite, blueprint_type_writes, kv_type_writes, kv_writes, nf_data_type_writes, nf_data_writes,
    nf_id_type_writes, schema_writes,
};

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

/// An object's info, from its `TypeInfo`: `None` when the substate is not an object's.
#[must_use]
pub fn object_info(type_info: &[u8]) -> Option<ObjectInfo> {
    match scrypto_decode::<TypeInfoSubstate>(type_info).ok()? {
        TypeInfoSubstate::Object(info) => Some(info),
        _ => None,
    }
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
    entry_parts(entry).map(|(payload, _)| payload)
}

/// A key-value entry's payload (as [`entry_payload`]) and whether it is locked.
///
/// # Errors
/// [`NotAnEntry`].
pub fn entry_parts(entry: &[u8]) -> Result<(Option<Vec<u8>>, bool), NotAnEntry> {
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
    let mut fields = fields.into_iter();
    let payload = match fields.next() {
        Some(ScryptoValue::Enum {
            discriminator: 0, ..
        }) => None,
        Some(ScryptoValue::Enum {
            discriminator: 1,
            fields,
        }) => {
            let value = fields.into_iter().next().ok_or(NotAnEntry)?;
            Some(scrypto_encode(&value).map_err(|_| NotAnEntry)?)
        }
        _ => return Err(NotAnEntry),
    };
    let locked = match fields.next() {
        Some(ScryptoValue::Enum {
            discriminator,
            fields,
        }) if discriminator <= 1 && fields.is_empty() => discriminator == 1,
        _ => return Err(NotAnEntry),
    };
    Ok((payload, locked))
}

/// Where an entry sorts among those a transaction created when its place in that transaction
/// is not known (`unknown`): by the first bytes of its key's hash, the order the node stores
/// them in, which is the order the Gateway numbers them in (seen on Stokenet's key-value keys
/// and non-fungible ids created before the node's receipts). A known place is kept.
#[must_use]
pub fn storage_order_place(place: u32, unknown: u32, key: &[u8]) -> u32 {
    if place != unknown {
        return place;
    }
    let digest = radix_common::crypto::hash(key);
    let mut head = [0u8; 4];
    head.copy_from_slice(&digest.0[..4]);
    u32::from_be_bytes(head)
}

/// The main partition of a key-value store: its entries.
pub const KV_ENTRIES_PARTITION: u8 = 64;

/// Every type a blueprint definition entry's interface names.
#[must_use]
pub fn blueprint_types(entry: &[u8]) -> Vec<(String, ScopedTypeId)> {
    blueprint_definition(entry)
        .map(|d| d.interface.types.into_iter().collect())
        .unwrap_or_default()
}

/// A blueprint definition entry's definition (`V1(BlueprintDefinition)`).
#[must_use]
pub fn blueprint_definition(entry: &[u8]) -> Option<BlueprintDefinition> {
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

#[cfg(test)]
#[path = "nf_schema/tests/mod.rs"]
mod tests;
