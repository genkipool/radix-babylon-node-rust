use super::*;

/// A key-value entry holding `value`, unlocked.
fn kv_entry(value: ScryptoValue) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![value],
                },
                unit(0),
            ],
        }],
    })
    .unwrap()
}

/// Substates naming a schema and a blueprint type of `package`, and `badge`'s id type and data
/// type (the `ticket` type, local to the schema hashed `[3; 32]`).
fn type_substates(
    package: NodeId,
    badge: NodeId,
    ticket: ScopedTypeId,
    data_type: &GenericSubstitution,
) -> Vec<(Vec<u8>, Vec<u8>)> {
    use radix_engine_interface::blueprints::package::{
        BlueprintDefinition, BlueprintInterface, BlueprintType, BlueprintVersionKey,
        IndexedStateSchema,
    };
    use radix_engine_interface::types::{BlueprintInfo, ObjectInfo, ObjectType, OuterObjectInfo};
    let map_sort = |key: &[u8]| [&hash(key).0[..20], key].concat();
    let schema_hash = SchemaHash(Hash([3; 32]));
    let value_of = |bytes: Vec<u8>| scrypto_decode::<ScryptoValue>(&bytes).unwrap();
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
            types: [("Ticket".to_string(), ticket)].into_iter().collect(),
        },
        function_exports: index_map_new(),
        hook_exports: index_map_new(),
    };
    let info = ObjectInfo {
        blueprint_info: BlueprintInfo {
            blueprint_id: BlueprintId::new(&RESOURCE_PACKAGE, "NonFungibleResourceManager"),
            blueprint_version:
                radix_engine_interface::blueprints::package::BlueprintVersion::default(),
            outer_obj_info: OuterObjectInfo::None,
            features: index_set_new(),
            generic_substitutions: vec![data_type.clone()],
        },
        object_type: ObjectType::Global {
            modules: index_map_new(),
        },
    };
    vec![
        (
            db_key(
                &package,
                1,
                &map_sort(&scrypto_encode(&schema_hash).unwrap()),
            ),
            kv_entry(ScryptoValue::U8 { value: 9 }),
        ),
        (
            db_key(
                &package,
                65,
                &map_sort(&scrypto_encode(&BlueprintVersionKey::new_default("Shop")).unwrap()),
            ),
            kv_entry(ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![value_of(scrypto_encode(&definition).unwrap())],
            }),
        ),
        (
            db_key(&badge, 64, &[0]),
            scrypto_encode(&ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![ScryptoValue::Tuple {
                    fields: vec![
                        ScryptoValue::Enum {
                            discriminator: 0,
                            fields: vec![ScryptoValue::Enum {
                                discriminator: 1,
                                fields: vec![],
                            }],
                        },
                        ScryptoValue::Enum {
                            discriminator: 1,
                            fields: vec![],
                        },
                    ],
                }],
            })
            .unwrap(),
        ),
        (
            db_key(&badge, 0, &[0]),
            scrypto_encode(&ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![value_of(scrypto_encode(&info).unwrap())],
            })
            .unwrap(),
        ),
    ]
}

#[test]
fn schemas_blueprint_types_and_data_types_are_seeded() {
    let package = node(EntityType::GlobalPackage, 4);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let ticket = ScopedTypeId(SchemaHash(Hash([3; 32])), LocalTypeId::SchemaLocalIndex(2));
    let data_type = GenericSubstitution::Local(ticket);
    let extra = type_substates(package, badge, ticket, &data_type);
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(
        &dir.path().join("node"),
        Some(3),
        false,
        &extra,
        &History::default(),
    );
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    assert_eq!(
        (report.schemas, report.blueprint_types, report.nf_data_types),
        (1, 1, 1)
    );
    assert_eq!(
        store.lookup(Table::Schema, &[package.as_bytes(), &[3; 32][..]].concat()),
        Ok(Some(vec![0x5c, 0x07, 9]))
    );
    assert_eq!(
        store.lookup(
            Table::BlueprintType,
            &radixd_index_store::blueprint_type_key(package.as_bytes(), "Shop", "Ticket")
        ),
        Ok(Some(
            [&[3; 32][..], &scrypto_encode(&ticket.1).unwrap()].concat()
        ))
    );
    assert_eq!(
        store.lookup(Table::NfDataType, badge.as_bytes()),
        Ok(Some(scrypto_encode(&data_type).unwrap()))
    );
    assert_eq!(
        store.lookup(Table::NfIdType, badge.as_bytes()),
        Ok(Some(scrypto_encode(&NonFungibleIdType::Integer).unwrap()))
    );
}

/// A key-value entry (`KeyValueEntrySubstate` V1): an optional `u8`, locked or not.
fn kv_entry_bytes(value: Option<u8>, locked: bool) -> Vec<u8> {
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

/// A key-value store's type substitution `n` (a local type of schema `[n; 32]`).
fn kv_sub(n: u8) -> GenericSubstitution {
    GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([n; 32])),
        LocalTypeId::SchemaLocalIndex(usize::from(n)),
    ))
}

/// A key-value store's `TypeInfo`: `KeyValueStore(KeyValueStoreInfo { { key, value, allow
/// ownership } })`.
fn kv_store_info(key: &GenericSubstitution, value: &GenericSubstitution) -> Vec<u8> {
    let value_of = |s: &GenericSubstitution| {
        scrypto_decode::<ScryptoValue>(&scrypto_encode(s).unwrap()).unwrap()
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![ScryptoValue::Tuple {
                fields: vec![
                    value_of(key),
                    value_of(value),
                    ScryptoValue::Bool { value: false },
                ],
            }],
        }],
    })
    .unwrap()
}

fn kv_rows(store: &Store, kv: &NodeId) -> Vec<KvRow> {
    store
        .scan_prefix(Table::KvEntry, kv.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(k, v)| {
            let (value, locked) = radixd_index_store::decode_kv_entry(&v).unwrap();
            let (key, version) = k[30..].split_at(k.len() - 38);
            (
                key.to_vec(),
                u64::from_be_bytes(version.try_into().unwrap()),
                value.map(<[u8]>::to_vec),
                locked,
            )
        })
        .collect()
}

#[test]
fn key_value_entries_counts_and_types_are_seeded() {
    let kv = node(EntityType::InternalKeyValueStore, 5);
    // Two more stores: one holding two values, one holding none.
    let full = node(EntityType::InternalKeyValueStore, 6);
    let empty = node(EntityType::InternalKeyValueStore, 7);
    let sub = kv_sub;
    let info = kv_store_info(&sub(1), &sub(2));
    let key = |n: u8| scrypto_encode(&n).unwrap();
    let map_sort = |key: &[u8]| [&hash(key).0[..20], key].concat();
    let extra = vec![
        (db_key(&kv, 0, &[0]), info),
        (
            db_key(&kv, 64, &map_sort(&key(1))),
            kv_entry_bytes(Some(9), true),
        ),
        (
            db_key(&kv, 64, &map_sort(&key(2))),
            kv_entry_bytes(None, false),
        ),
        (
            db_key(&full, 64, &map_sort(&key(1))),
            kv_entry_bytes(Some(1), false),
        ),
        (
            db_key(&full, 64, &map_sort(&key(2))),
            kv_entry_bytes(Some(2), false),
        ),
        (
            db_key(&empty, 64, &map_sort(&key(1))),
            kv_entry_bytes(None, false),
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(
        &dir.path().join("node"),
        Some(3),
        false,
        &extra,
        &History::default(),
    );
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    assert_eq!(
        (report.kv_entries, report.kv_counts, report.kv_types),
        (5, 2, 1)
    );
    let entries = kv_rows(&store, &kv);
    let tip = report.tip;
    // The test's tree writes these substates at version 2: their leaves' version.
    let leaf = 2;
    assert_eq!(
        entries,
        [
            (key(1), leaf, Some(vec![0x5c, 0x07, 9]), true),
            (key(2), leaf, None, false),
        ]
    );
    for n in [1, 2] {
        assert_eq!(
            store.lookup(Table::KvKey, &[kv.as_bytes(), &key(n)[..]].concat()),
            Ok(Some(radixd_index_store::nf_mint_value(
                leaf,
                radixd_index_store::MINT_PLACE_UNKNOWN
            )))
        );
    }
    // No receipt creates them: ordered by their hash.
    let unknown = radixd_index_store::MINT_PLACE_UNKNOWN;
    let mut order: Vec<Vec<u8>> = [1, 2]
        .map(|n| {
            radixd_index_store::nf_mint_order_key(
                kv.as_bytes(),
                leaf,
                radixd_ingest::storage_order_place(unknown, unknown, &key(n)),
                &key(n),
            )
        })
        .to_vec();
    order.sort();
    let keys: Vec<Vec<u8>> = store
        .scan_prefix(Table::KvKeyOrder, kv.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(keys, order);
    // One entry holds a value: the count at the tip.
    assert_eq!(
        store.lookup(
            Table::KvCount,
            &[kv.as_bytes(), &tip.to_be_bytes()[..]].concat()
        ),
        Ok(Some(1u64.to_be_bytes().to_vec()))
    );
    let count = |of: &NodeId| store.scan_prefix(Table::KvCount, of.as_bytes()).unwrap();
    assert_eq!(
        count(&full),
        [(
            [full.as_bytes(), &tip.to_be_bytes()[..]].concat(),
            2u64.to_be_bytes().to_vec()
        )]
    );
    assert_eq!(count(&empty), []);
    assert_eq!(
        store.lookup(Table::KvType, kv.as_bytes()),
        Ok(Some(scrypto_encode(&(sub(1), sub(2))).unwrap()))
    );
}
