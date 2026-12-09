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
use radix_engine_interface::types::ObjectInfo;

/// A node's schema partition (the engine's `SCHEMAS_PARTITION`).
pub const SCHEMAS_PARTITION: u8 = 1;

/// A package's blueprint definitions: the first key-value collection after its fields.
pub const BLUEPRINT_DEFINITIONS_PARTITION: u8 = 65;

/// radix-engine's `TypeInfoSubstate`, mirrored so it decodes the same; only `Object` is read.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
#[expect(
    clippy::large_enum_variant,
    reason = "decoded once per lookup and dropped; mirrors the engine's layout"
)]
enum TypeInfoSubstate {
    Object(ObjectInfo),
    KeyValueStore(ScryptoValue),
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
fn entry_value(entry: &[u8]) -> Option<Vec<u8>> {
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
    let ScryptoValue::Enum {
        discriminator: 0,
        fields,
    } = scrypto_decode::<ScryptoValue>(&entry_value(entry)?).ok()?
    else {
        return None;
    };
    let definition: BlueprintDefinition =
        scrypto_decode(&scrypto_encode(fields.first()?).ok()?).ok()?;
    definition.interface.types.get(type_name).copied()
}

#[cfg(test)]
#[path = "nf_schema_tests.rs"]
mod tests;
