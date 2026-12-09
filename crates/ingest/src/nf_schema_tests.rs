#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::BlueprintVersion;
use radix_engine_interface::types::{BlueprintInfo, ObjectInfo, ObjectType, OuterObjectInfo};

use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{
    KvWrite, NotAnEntry, TypeInfoSubstate, blueprint_type, blueprint_type_writes, blueprint_types,
    data_type, entry_parts, entry_payload, entry_value, id_type, kv_type_writes, kv_types,
    kv_writes, nf_data_type_writes, nf_data_writes, nf_id_type_writes, schema_entry, schema_writes,
};
use crate::tests::{node, receipt};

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

#[test]
fn the_data_type_is_the_first_generic_substitution_of_an_object() {
    let local = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([7; 32])),
        LocalTypeId::SchemaLocalIndex(3),
    ));
    let remote = GenericSubstitution::Remote(BlueprintTypeIdentifier {
        package_address: RESOURCE_PACKAGE,
        blueprint_name: "Badges".into(),
        type_name: "Badge".into(),
    });
    assert_eq!(
        data_type(&object(vec![local.clone(), remote.clone()])),
        Some(local.clone())
    );
    assert_eq!(
        data_type(&object(vec![remote.clone()])),
        Some(remote.clone())
    );
    assert_eq!(data_type(&object(vec![])), None);
    // Not an object's TypeInfo, or not one at all.
    let store = kv_store_info(&local, &remote);
    assert_eq!(data_type(&store), None);
    assert_eq!(data_type(&[0x5c, 0x21, 0x00]), None);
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

#[test]
fn a_key_value_store_s_type_info_gives_its_key_and_value_types() {
    let local = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([1; 32])),
        LocalTypeId::SchemaLocalIndex(0),
    ));
    let remote = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([2; 32])),
        LocalTypeId::SchemaLocalIndex(3),
    ));
    assert_eq!(
        kv_types(&kv_store_info(&local, &remote)),
        Some((local.clone(), remote.clone()))
    );
    // An object's TypeInfo, or not a TypeInfo: nothing.
    assert_eq!(kv_types(&object(vec![local])), None);
    assert_eq!(kv_types(&[0x5c, 0x21, 0x00]), None);
}

#[derive(ScryptoSbor)]
struct Badge {
    level: u8,
}

#[test]
fn a_schema_entry_gives_its_schema_and_an_empty_one_nothing() {
    let (local, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    let value: ScryptoValue = scrypto_decode(&scrypto_encode(&schema).unwrap()).unwrap();
    assert_eq!(schema_entry(&entry(Some(value))), Some(schema));
    assert!(matches!(local, LocalTypeId::SchemaLocalIndex(_)));
    assert_eq!(schema_entry(&entry(None)), None);
    // A value that is not a schema, and bytes that are not an entry.
    assert_eq!(
        schema_entry(&entry(Some(ScryptoValue::U8 { value: 1 }))),
        None
    );
    assert_eq!(entry_value(&[0x5c, 0x21, 0x00]), None);
    assert_eq!(
        entry_value(&entry(Some(ScryptoValue::U8 { value: 9 }))),
        Some(vec![0x5c, 0x07, 9])
    );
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

#[test]
fn an_entry_s_payload_is_its_value_with_the_prefix_or_nothing_when_empty() {
    assert_eq!(
        entry_payload(&entry(Some(ScryptoValue::U8 { value: 9 }))),
        Ok(Some(vec![0x5c, 0x07, 9]))
    );
    assert_eq!(entry_payload(&entry(None)), Ok(None));
    assert_eq!(entry_payload(&[0x5c, 0x21, 0x00]), Err(NotAnEntry));
    assert_eq!(entry_payload(&[1, 2, 3]), Err(NotAnEntry));
}

#[test]
fn data_writes_are_creates_and_updates_of_a_non_fungible_resource_s_data() {
    use SubstateChangeAction::{Create, Delete, Update};
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let fungible = node(EntityType::GlobalFungibleResourceManager, 3);
    let id = |n: u64| scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap();
    let u8_entry = |v| entry(Some(ScryptoValue::U8 { value: v }));
    let r = writing(vec![
        (
            nft,
            65,
            SubstateKey::Map(id(1)),
            Create { new: u8_entry(1) },
        ),
        (
            nft,
            65,
            SubstateKey::Map(id(2)),
            Update {
                new: entry(None),
                previous: u8_entry(2),
            },
        ),
        (
            nft,
            65,
            SubstateKey::Map(id(3)),
            Delete {
                previous: u8_entry(3),
            },
        ),
        (nft, 64, SubstateKey::Field(0), Create { new: u8_entry(4) }),
        (
            fungible,
            65,
            SubstateKey::Map(id(5)),
            Create { new: u8_entry(5) },
        ),
    ]);
    assert_eq!(
        nf_data_writes(&r),
        Ok(vec![
            (nft, id(1), Some(vec![0x5c, 0x07, 1])),
            (nft, id(2), None)
        ])
    );
    // A value that is not an entry is refused.
    let bad = writing(vec![(
        nft,
        65,
        SubstateKey::Map(id(1)),
        Create { new: vec![1] },
    )]);
    assert!(nf_data_writes(&bad).is_err());
}

#[test]
fn schemas_and_data_types_are_read_from_their_writes() {
    use SubstateChangeAction::{Create, Delete};
    let (_, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    let schema_bytes = scrypto_encode(&schema).unwrap();
    let schema_value: ScryptoValue = scrypto_decode(&schema_bytes).unwrap();
    let hash = SchemaHash(Hash([3; 32]));
    let package = node(EntityType::GlobalPackage, 4);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let local = GenericSubstitution::Local(ScopedTypeId(hash, LocalTypeId::SchemaLocalIndex(0)));
    let r = writing(vec![
        (
            package,
            1,
            SubstateKey::Map(scrypto_encode(&hash).unwrap()),
            Create {
                new: entry(Some(schema_value.clone())),
            },
        ),
        // Removed, and a key that is not a hash: left out.
        (
            nft,
            1,
            SubstateKey::Map(scrypto_encode(&SchemaHash(Hash([4; 32]))).unwrap()),
            Delete {
                previous: entry(Some(schema_value)),
            },
        ),
        (
            nft,
            1,
            SubstateKey::Map(vec![0x5c, 0x07, 1]),
            Create { new: entry(None) },
        ),
        (
            nft,
            0,
            SubstateKey::Field(0),
            Create {
                new: object(vec![local.clone()]),
            },
        ),
        (
            package,
            0,
            SubstateKey::Field(0),
            Create {
                new: object(vec![local.clone()]),
            },
        ),
    ]);
    assert_eq!(schema_writes(&r), vec![(package, hash, schema_bytes)]);
    assert_eq!(nf_data_type_writes(&r), vec![(nft, local)]);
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

#[test]
fn a_blueprint_definition_names_its_types() {
    use SubstateChangeAction::{Create, Delete};
    use radix_engine_interface::blueprints::package::BlueprintVersionKey;
    let a = ScopedTypeId(SchemaHash(Hash([1; 32])), LocalTypeId::SchemaLocalIndex(4));
    let b = ScopedTypeId(SchemaHash(Hash([2; 32])), LocalTypeId::SchemaLocalIndex(7));
    let entry_bytes = definition(&[("Badge", a), ("Ticket", b)]);
    assert_eq!(blueprint_type(&entry_bytes, "Ticket"), Some(b));
    assert_eq!(blueprint_type(&entry_bytes, "Other"), None);
    assert_eq!(
        blueprint_types(&entry_bytes),
        vec![("Badge".to_string(), a), ("Ticket".to_string(), b)]
    );
    // Not versioned V1, or not an entry: nothing.
    assert_eq!(blueprint_types(&entry(None)), vec![]);
    assert_eq!(blueprint_type(&[1, 2], "Badge"), None);

    let package = node(EntityType::GlobalPackage, 4);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let key = |name: &str| {
        SubstateKey::Map(scrypto_encode(&BlueprintVersionKey::new_default(name)).unwrap())
    };
    let r = writing(vec![
        (
            package,
            65,
            key("Shop"),
            Create {
                new: entry_bytes.clone(),
            },
        ),
        (
            package,
            65,
            key("Gone"),
            Delete {
                previous: entry_bytes.clone(),
            },
        ),
        (
            package,
            65,
            SubstateKey::Map(vec![0x5c, 0x07, 1]),
            Create {
                new: entry_bytes.clone(),
            },
        ),
        (
            nft,
            65,
            key("NotAPackage"),
            Create {
                new: entry_bytes.clone(),
            },
        ),
        (
            package,
            64,
            key("OtherPartition"),
            Create { new: entry_bytes },
        ),
    ]);
    assert_eq!(
        blueprint_type_writes(&r),
        vec![
            (package, "Shop".to_string(), "Badge".to_string(), a),
            (package, "Shop".to_string(), "Ticket".to_string(), b)
        ]
    );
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

#[test]
fn a_resource_s_id_type_is_its_main_field_zero() {
    use SubstateChangeAction::Create;
    for (d, kind) in [
        (0, NonFungibleIdType::String),
        (1, NonFungibleIdType::Integer),
        (2, NonFungibleIdType::Bytes),
        (3, NonFungibleIdType::RUID),
    ] {
        assert_eq!(id_type(&id_type_field(d)), Some(kind));
    }
    assert_eq!(id_type(&id_type_field(4)), None);
    assert_eq!(id_type(&entry(None)), None);
    assert_eq!(id_type(&[1, 2]), None);
    // An id type with fields is not one.
    let with_fields = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![ScryptoValue::U8 { value: 1 }],
                }],
            }],
        }],
    })
    .unwrap();
    assert_eq!(id_type(&with_fields), None);

    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let fungible = node(EntityType::GlobalFungibleResourceManager, 3);
    let r = writing(vec![
        (
            nft,
            64,
            SubstateKey::Field(1),
            Create {
                new: id_type_field(1),
            },
        ),
        (
            nft,
            64,
            SubstateKey::Field(0),
            Create {
                new: id_type_field(3),
            },
        ),
        (
            nft,
            0,
            SubstateKey::Field(0),
            Create {
                new: id_type_field(2),
            },
        ),
        (
            fungible,
            64,
            SubstateKey::Field(0),
            Create {
                new: id_type_field(1),
            },
        ),
    ]);
    assert_eq!(nf_id_type_writes(&r), vec![(nft, NonFungibleIdType::RUID)]);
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

#[test]
fn an_entry_s_parts_are_its_payload_and_its_lock() {
    assert_eq!(
        entry_parts(&entry_locked(Some(4), true)),
        Ok((Some(vec![0x5c, 0x07, 4]), true))
    );
    assert_eq!(entry_parts(&entry_locked(None, false)), Ok((None, false)));
    // A lock that is neither, or missing: not an entry.
    let bad_lock = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 0,
                    fields: vec![],
                },
                ScryptoValue::Enum {
                    discriminator: 2,
                    fields: vec![],
                },
            ],
        }],
    })
    .unwrap();
    assert_eq!(entry_parts(&bad_lock), Err(NotAnEntry));
    let lock_with_fields = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 0,
                    fields: vec![],
                },
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![ScryptoValue::U8 { value: 1 }],
                },
            ],
        }],
    })
    .unwrap();
    assert_eq!(entry_parts(&lock_with_fields), Err(NotAnEntry));
    let no_lock = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![],
            }],
        }],
    })
    .unwrap();
    assert_eq!(entry_parts(&no_lock), Err(NotAnEntry));
}

#[test]
fn kv_writes_give_each_entry_s_value_lock_creation_and_count_change() {
    use SubstateChangeAction::{Create, Delete, Update};
    let store = node(EntityType::InternalKeyValueStore, 3);
    let other = node(EntityType::InternalKeyValueStore, 4);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let key = |n: u8| scrypto_encode(&n).unwrap();
    let e = entry_locked;
    let r = writing(vec![
        (
            store,
            64,
            SubstateKey::Map(key(1)),
            Create {
                new: e(Some(1), false),
            },
        ),
        (
            store,
            64,
            SubstateKey::Map(key(2)),
            Create { new: e(None, true) },
        ),
        (
            store,
            64,
            SubstateKey::Map(key(3)),
            Update {
                new: e(Some(3), true),
                previous: e(None, false),
            },
        ),
        (
            store,
            64,
            SubstateKey::Map(key(4)),
            Update {
                new: e(None, false),
                previous: e(Some(4), false),
            },
        ),
        (
            store,
            64,
            SubstateKey::Map(key(5)),
            Update {
                new: e(Some(6), false),
                previous: e(Some(5), false),
            },
        ),
        (
            other,
            64,
            SubstateKey::Map(key(6)),
            Delete {
                previous: e(Some(6), false),
            },
        ),
        (
            other,
            64,
            SubstateKey::Map(key(7)),
            Delete {
                previous: e(None, false),
            },
        ),
        // Another partition, or another kind of node: left out.
        (
            store,
            0,
            SubstateKey::Field(0),
            Create {
                new: e(Some(1), false),
            },
        ),
        (
            nft,
            64,
            SubstateKey::Map(key(8)),
            Create {
                new: e(Some(1), false),
            },
        ),
    ]);
    let w = |store, n, value: Option<u8>, locked, created, delta| KvWrite {
        store,
        key: key(n),
        value: value.map(|v| vec![0x5c, 0x07, v]),
        locked,
        created,
        delta,
    };
    assert_eq!(
        kv_writes(&r),
        Ok(vec![
            w(store, 1, Some(1), false, true, 1),
            w(store, 2, None, true, true, 0),
            w(store, 3, Some(3), true, false, 1),
            w(store, 4, None, false, false, -1),
            w(store, 5, Some(6), false, false, 0),
            w(other, 6, None, false, false, -1),
            w(other, 7, None, false, false, 0),
        ])
    );
}

#[test]
fn kv_writes_refuse_what_is_not_an_entry() {
    use SubstateChangeAction::{Create, Delete};
    let store = node(EntityType::InternalKeyValueStore, 3);
    let key = |n: u8| scrypto_encode(&n).unwrap();
    let e = entry_locked;
    let field = writing(vec![(
        store,
        64,
        SubstateKey::Field(0),
        Create {
            new: e(Some(1), false),
        },
    )]);
    assert!(kv_writes(&field).is_err());
    let bad = writing(vec![(
        store,
        64,
        SubstateKey::Map(key(1)),
        Create { new: vec![1] },
    )]);
    assert!(kv_writes(&bad).is_err());
    let bad_previous = writing(vec![(
        store,
        64,
        SubstateKey::Map(key(1)),
        Delete { previous: vec![1] },
    )]);
    assert!(kv_writes(&bad_previous).is_err());
}

#[test]
fn kv_type_writes_give_the_types_of_stores_a_transaction_created() {
    use SubstateChangeAction::{Create, Update};
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let key = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([1; 32])),
        LocalTypeId::SchemaLocalIndex(0),
    ));
    let value = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([2; 32])),
        LocalTypeId::SchemaLocalIndex(1),
    ));
    let info = kv_store_info(&key, &value);
    let r = writing(vec![
        (kv, 0, SubstateKey::Field(0), Create { new: info.clone() }),
        // Another node kind, or another field: left out.
        (nft, 0, SubstateKey::Field(0), Create { new: info.clone() }),
    ]);
    assert_eq!(kv_type_writes(&r), vec![(kv, (key.clone(), value.clone()))]);
    let other_field = writing(vec![(
        kv,
        0,
        SubstateKey::Field(1),
        Create { new: info.clone() },
    )]);
    assert_eq!(kv_type_writes(&other_field), vec![]);
    let updated = writing(vec![(
        kv,
        0,
        SubstateKey::Field(0),
        Update {
            new: info.clone(),
            previous: info,
        },
    )]);
    assert_eq!(kv_type_writes(&updated), vec![(kv, (key, value))]);
}
