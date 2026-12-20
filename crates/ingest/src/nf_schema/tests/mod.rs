#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::BlueprintVersion;
use radix_engine_interface::types::{BlueprintInfo, ObjectInfo, ObjectType, OuterObjectInfo};

use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{
    NotAnEntry, TypeInfoSubstate, blueprint_type, blueprint_type_writes, blueprint_types,
    data_type, entry_parts, entry_payload, entry_value, id_type, kv_type_writes, kv_types,
    kv_writes, nf_data_type_writes, nf_data_writes, nf_id_type_writes, schema_entry, schema_writes,
};
use crate::tests::{node, receipt};
use crate::{KV_ENTRIES_PARTITION, MapWrite};

mod data;
mod definitions;
mod entries;
mod genesis;
mod shapes;
mod types;

fn object(substitutions: Vec<GenericSubstitution>) -> Vec<u8> {
    scrypto_encode(&TypeInfoSubstate::Object(ObjectInfo {
        blueprint_info: BlueprintInfo {
            blueprint_id: BlueprintId::new(&RESOURCE_PACKAGE, "NonFungibleResourceManager"),
            blueprint_version: BlueprintVersion::default(),
            outer_obj_info: OuterObjectInfo::None,
            features: index_set_new(),
            generic_substitutions: substitutions,
        },
        object_type: ObjectType::Global {
            modules: index_map_new(),
        },
    }))
    .unwrap()
}

/// A key-value entry substate holding `value` (`None`: an empty entry).
fn entry(value: Option<ScryptoValue>) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = match value {
        Some(v) => ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![v],
        },
        None => unit(0),
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(0)],
        }],
    })
    .unwrap()
}

/// A key-value store's `TypeInfo` (`KeyValueStore(KeyValueStoreInfo { { key, value, allow
/// ownership } })`), from plain SBOR values.
fn kv_store_info(key: &GenericSubstitution, value: &GenericSubstitution) -> Vec<u8> {
    let as_value = |s: &GenericSubstitution| {
        scrypto_decode::<ScryptoValue>(&scrypto_encode(s).unwrap()).unwrap()
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![ScryptoValue::Tuple {
                fields: vec![
                    as_value(key),
                    as_value(value),
                    ScryptoValue::Bool { value: false },
                ],
            }],
        }],
    })
    .unwrap()
}

#[derive(ScryptoSbor)]
struct Badge {
    level: u8,
}

/// A receipt writing `changes` to (node, partition, key).
fn writing(
    changes: Vec<(NodeId, u8, SubstateKey, SubstateChangeAction)>,
) -> LedgerTransactionReceipt {
    let mut r = receipt(vec![]);
    for (n, partition, key, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(partition))
            .or_insert_with(index_map_new)
            .insert(key, change);
    }
    r
}

/// A package's blueprint definition entry (`V1(BlueprintDefinition)`) naming `types`.
fn definition(types: &[(&str, ScopedTypeId)]) -> Vec<u8> {
    use radix_engine_interface::blueprints::package::{
        BlueprintDefinition, BlueprintInterface, BlueprintType, IndexedStateSchema,
    };
    let definition = BlueprintDefinition {
        interface: BlueprintInterface {
            blueprint_type: BlueprintType::Outer,
            is_transient: false,
            generics: vec![],
            feature_set: index_set_new(),
            state: IndexedStateSchema {
                fields: None,
                collections: vec![],
                num_logical_partitions: 0,
            },
            functions: index_map_new(),
            events: index_map_new(),
            types: types.iter().map(|(n, t)| ((*n).to_string(), *t)).collect(),
        },
        function_exports: index_map_new(),
        hook_exports: index_map_new(),
    };
    let value: ScryptoValue = scrypto_decode(&scrypto_encode(&definition).unwrap()).unwrap();
    entry(Some(ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![value],
    }))
}

/// A resource manager's id type field holding `discriminator` (`V1 { V1(kind), lock }`).
fn id_type_field(discriminator: u8) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 0,
                    fields: vec![unit(discriminator)],
                },
                unit(1),
            ],
        }],
    })
    .unwrap()
}

/// An entry holding a `u8` (or empty), locked or not.
fn entry_locked(value: Option<u8>, locked: bool) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = value.map_or(unit(0), |v| ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::U8 { value: v }],
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(u8::from(locked))],
        }],
    })
    .unwrap()
}
