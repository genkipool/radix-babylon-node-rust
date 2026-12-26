use super::*;
use radixd_index_store::Rows;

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
    let (_dir, store, report) = seeded_with(&extra);
    assert_eq!(
        (report.schemas, report.blueprint_types, report.nf_data_types),
        (1, 1, 1)
    );
    assert_eq!(
        store.lookup(Table::Schema, &[package.as_bytes(), &[3; 32][..]].concat()),
        Ok(Some(vec![0x5c, 0x07, 9]))
    );
    // Alone in its transaction: first in its order, and no receipt needed.
    let order = radixd_index_store::first_seen_order_key(package.as_bytes(), 2, 0, &[3; 32]);
    assert_eq!(
        store.scan_prefix(Table::SchemaOrder, &[]),
        Ok(vec![(order, vec![])])
    );
    assert_eq!(
        (report.schema_ties_ordered, report.schema_ties_unverifiable),
        (0, 0)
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
    let (_dir, store, report) = seeded_with(&extra);
    assert_eq!(
        (report.kv_entries, report.kv_counts, report.kv_types),
        (5, 2, 1)
    );
    let entries = entry_rows(&store, Table::KvEntry, &kv);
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
            Ok(Some(radixd_index_store::first_seen_value(
                leaf,
                radixd_index_store::PLACE_UNKNOWN
            )))
        );
    }
    // No receipt creates them: ordered by their hash.
    let unknown = radixd_index_store::PLACE_UNKNOWN;
    let mut order: Vec<Vec<u8>> = [1, 2]
        .map(|n| {
            radixd_index_store::first_seen_order_key(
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

#[test]
fn key_value_entries_are_dated_by_the_receipts_that_write_them() {
    // The usual node's store: its owner is known, as a receipt that writes it needs.
    let kv = node(EntityType::InternalKeyValueStore, 4);
    let key = |n: u8| scrypto_encode(&n).unwrap();
    // Seven entries whose leaves are at 2, all holding a value.
    let extra: Vec<_> = (1..=7u8)
        .map(|n| {
            let sort = [&hash(key(n)).0[..20], &key(n)[..]].concat();
            (db_key(&kv, 64, &sort), kv_entry_bytes(Some(n), false))
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let history = History::default();
    let (db, _) = write_node_full(&dir.path().join("node"), Some(3), false, &extra, &history);
    // Created at their leaf: 1. Created before it: 2 and 3. Only updated at it: 4. By no
    // receipt: 5, 6 and 7.
    for (version, n, creates) in [(1, 2, true), (1, 3, true), (2, 1, true), (2, 4, false)] {
        let at = u64::to_be_bytes(version);
        let receipts = db.cf_handle(RECEIPTS).unwrap();
        let stored = db.get_cf(receipts, at).unwrap().unwrap();
        let mut receipt = radixd_ledger_types::decode_receipt(&stored).unwrap();
        let new = kv_entry_bytes(Some(n), false);
        let action = if creates {
            SubstateChangeAction::Create { new }
        } else {
            let previous = kv_entry_bytes(None, false);
            SubstateChangeAction::Update { new, previous }
        };
        let change = (kv, 64, SubstateKey::Map(key(n)), action);
        radixd_ledger_types::test_support::add_change(&mut receipt, change);
        let edited = scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap();
        db.put_cf(receipts, at, edited).unwrap();
    }
    let (store, report) = seed_both_ways(dir.path());
    assert_eq!(
        (
            report.kv_versions_confirmed,
            report.kv_versions_corrected,
            report.kv_versions_unverifiable
        ),
        (2, 2, 3)
    );
    assert_eq!(
        (report.kv_first_seen_known, report.kv_first_seen_unknown),
        (3, 4)
    );
    let versions: Vec<_> = entry_rows(&store, Table::KvEntry, &kv)
        .into_iter()
        .map(|(key, version, ..)| (key, version))
        .collect();
    let expected = [(1, 2), (2, 1), (3, 1), (4, 2), (5, 2), (6, 2), (7, 2)];
    assert_eq!(versions, expected.map(|(n, version)| (key(n), version)));
}
