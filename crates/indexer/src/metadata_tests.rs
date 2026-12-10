#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::object_modules::metadata::MetadataValue;
use radixd_index_store::{
    MINT_PLACE_UNKNOWN, Store, Table, decode_kv_entry, decode_nf_mint, nf_mint_order_key,
};
use radixd_ingest::{Ancestry, METADATA_PARTITION};
use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
use radixd_ledger_types::{
    ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    LedgerTransactionReceipt, SubstateChangeAction,
};

use crate::stretch_batch;

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

fn key(name: &str) -> Vec<u8> {
    scrypto_encode(name).unwrap()
}

fn value(n: u8) -> MetadataValue {
    MetadataValue::U8(n)
}

/// A metadata entry substate as the engine stores it (`KeyValueEntrySubstate::V1` of
/// `VersionedMetadataEntry::V1`), unlocked.
fn stored(v: Option<u8>) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = v.map_or(unit(0), |v| ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![scrypto_decode(&scrypto_encode(&value(v)).unwrap()).unwrap()],
        }],
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(0)],
        }],
    })
    .unwrap()
}

/// A receipt writing `changes` to metadata entries (entity, key, change).
fn receipt(changes: Vec<(NodeId, &str, SubstateChangeAction)>) -> LedgerTransactionReceipt {
    let mut r = LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: vec![],
    };
    for (entity, name, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(entity)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(METADATA_PARTITION))
            .or_insert_with(index_map_new)
            .insert(SubstateKey::Map(key(name)), change);
    }
    r
}

fn commit(store: &Store, receipts: &[(u64, LedgerTransactionReceipt)]) {
    store
        .commit(&stretch_batch(receipts, &mut Ancestry::default(), Some(store)).unwrap())
        .unwrap();
}

/// The two stretches the checks read: entities `a` and `b`.
fn fixture(store: &Store, a: NodeId, b: NodeId) {
    commit(
        store,
        &[
            // 10: a gets "name" and "gone" (created removed), b gets "name".
            (
                10,
                receipt(vec![
                    (
                        a,
                        "name",
                        Create {
                            new: stored(Some(1)),
                        },
                    ),
                    (a, "gone", Create { new: stored(None) }),
                    (
                        b,
                        "name",
                        Create {
                            new: stored(Some(7)),
                        },
                    ),
                ]),
            ),
            // 11: a's "name" changes, "gone" gets a value; 12: a's "name" removed.
            (
                11,
                receipt(vec![
                    (
                        a,
                        "name",
                        Update {
                            new: stored(Some(2)),
                            previous: stored(Some(1)),
                        },
                    ),
                    (
                        a,
                        "gone",
                        Update {
                            new: stored(Some(3)),
                            previous: stored(None),
                        },
                    ),
                ]),
            ),
            (
                12,
                receipt(vec![(
                    a,
                    "name",
                    Update {
                        new: stored(None),
                        previous: stored(Some(2)),
                    },
                )]),
            ),
        ],
    );
    commit(
        store,
        &[(
            // 13 (another stretch): "name" back; "gone" deleted outright, which the Gateway
            // does not see; b gets "new".
            13,
            receipt(vec![
                (
                    a,
                    "name",
                    Update {
                        new: stored(Some(4)),
                        previous: stored(None),
                    },
                ),
                (
                    a,
                    "gone",
                    Delete {
                        previous: stored(Some(3)),
                    },
                ),
                (
                    b,
                    "new",
                    Create {
                        new: stored(Some(8)),
                    },
                ),
            ]),
        )],
    );
}

#[test]
fn metadata_entries_keep_their_history_first_sighting_and_the_entity_s_count() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let a = node(EntityType::GlobalAccount, 3);
    let b = node(EntityType::GlobalFungibleResourceManager, 4);
    fixture(&store, a, b);
    let entry = |entity: &NodeId, name: &str, v: u64| {
        store
            .lookup(
                Table::MetadataEntry,
                &[entity.as_bytes(), &key(name)[..], &v.to_be_bytes()].concat(),
            )
            .unwrap()
            .map(|row| {
                let (value, locked) = decode_kv_entry(&row).unwrap();
                (value.map(<[u8]>::to_vec), locked)
            })
    };
    let raw = |n: u8| Some((Some(scrypto_encode(&value(n)).unwrap()), false));
    assert_eq!(entry(&a, "name", 10), raw(1));
    assert_eq!(entry(&a, "name", 12), Some((None, false)));
    assert_eq!(entry(&a, "name", 13), raw(4));
    assert_eq!(entry(&a, "gone", 10), Some((None, false)));
    assert_eq!(entry(&a, "gone", 11), raw(3));
    assert_eq!(entry(&a, "gone", 13), None);
    // First sightings: "gone" counts though created removed; places run across entities in
    // the receipt's order; "name" keeps 10 though removed and put back in another stretch.
    let first = |entity: &NodeId, name: &str| {
        decode_nf_mint(
            &store
                .lookup(
                    Table::MetadataKey,
                    &[entity.as_bytes(), &key(name)[..]].concat(),
                )
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    };
    assert_eq!(
        [
            first(&a, "name"),
            first(&a, "gone"),
            first(&b, "name"),
            first(&b, "new")
        ],
        [(10, 0), (10, 1), (10, 2), (13, 0)]
    );
    let order: Vec<Vec<u8>> = store
        .scan_prefix(Table::MetadataKeyOrder, a.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    // The order table lists one transaction's new keys by their storage hash, as the Gateway.
    let hashed = |name: &str| {
        let k = key(name);
        nf_mint_order_key(
            a.as_bytes(),
            10,
            radixd_ingest::storage_order_place(MINT_PLACE_UNKNOWN, MINT_PLACE_UNKNOWN, &k),
            &k,
        )
    };
    let mut expected = vec![hashed("name"), hashed("gone")];
    expected.sort();
    assert_eq!(order, expected);
    // Counts of entries holding a value: a 1, 2, 1, 2 (the outright deletion not counted).
    let counts = |entity: &NodeId| -> Vec<(u64, u64)> {
        store
            .scan_prefix(Table::MetadataCount, entity.as_bytes())
            .unwrap()
            .into_iter()
            .map(|(k, v)| {
                (
                    u64::from_be_bytes(k[30..].try_into().unwrap()),
                    u64::from_be_bytes(v.try_into().unwrap()),
                )
            })
            .collect()
    };
    assert_eq!(counts(&a), [(10, 1), (11, 2), (12, 1), (13, 2)]);
    assert_eq!(counts(&b), [(10, 1), (13, 2)]);
}

#[test]
fn a_global_entity_is_kept_with_the_version_that_created_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let account = node(EntityType::GlobalAccount, 3);
    let pool = node(EntityType::GlobalOneResourcePool, 4);
    let creating = |nodes: &[NodeId]| {
        let mut r = receipt(vec![]);
        for n in nodes {
            r.state_changes
                .substate_level_changes
                .by_node_id
                .entry(*n)
                .or_insert_with(index_map_new)
                .entry(PartitionNumber(0))
                .or_insert_with(index_map_new)
                .insert(
                    SubstateKey::Field(0),
                    Create {
                        new: scrypto_encode(&()).unwrap(),
                    },
                );
        }
        r
    };
    commit(
        &store,
        &[(20, creating(&[pool])), (21, creating(&[account]))],
    );
    assert_eq!(
        store
            .lookup(Table::GlobalEntity, account.as_bytes())
            .unwrap(),
        Some(21u64.to_be_bytes().to_vec())
    );
    assert_eq!(
        store.lookup(Table::GlobalEntity, pool.as_bytes()).unwrap(),
        Some(20u64.to_be_bytes().to_vec())
    );
}

/// A receipt writing `changes` to any substate (entity, partition, key, change).
fn substate_receipt(
    changes: Vec<(NodeId, u8, SubstateKey, SubstateChangeAction)>,
) -> LedgerTransactionReceipt {
    let mut r = receipt(vec![]);
    for (entity, partition, key, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(entity)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(partition))
            .or_insert_with(index_map_new)
            .insert(key, change);
    }
    r
}

#[test]
fn details_substates_are_kept_with_each_write_s_version() {
    let sv = |n: u8| scrypto_encode(&n).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let component = node(EntityType::GlobalGenericComponent, 1);
    // Not kept: an internal entity.
    let internal = node(EntityType::InternalGenericComponent, 2);
    let rule_key = scrypto_encode("k").unwrap();
    commit(
        &store,
        &[
            (
                10,
                substate_receipt(vec![
                    (component, 64, SubstateKey::Field(0), Create { new: sv(1) }),
                    (internal, 64, SubstateKey::Field(0), Create { new: sv(1) }),
                    (
                        component,
                        6,
                        SubstateKey::Map(rule_key.clone()),
                        Create { new: sv(5) },
                    ),
                ]),
            ),
            (
                11,
                substate_receipt(vec![
                    (
                        component,
                        64,
                        SubstateKey::Field(0),
                        Update {
                            new: sv(2),
                            previous: sv(1),
                        },
                    ),
                    (
                        component,
                        6,
                        SubstateKey::Map(rule_key.clone()),
                        Delete { previous: sv(5) },
                    ),
                ]),
            ),
        ],
    );
    let rows = store.scan_prefix(Table::Substate, &[]).unwrap();
    let at =
        |p: u8, k: &[u8], v: u64| radixd_index_store::substate_key(component.as_bytes(), p, k, v);
    assert_eq!(
        rows,
        [
            (at(6, &rule_key, 10), sv(5)),
            (at(6, &rule_key, 11), vec![]),
            (at(64, &[0], 10), sv(1)),
            (at(64, &[0], 11), sv(2)),
        ]
    );
}

#[test]
fn each_transaction_s_blueprint_writes_are_kept_in_the_gateway_s_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let package = node(EntityType::GlobalPackage, 1);
    let bp = |name: &str| scrypto_encode(name).unwrap();
    let sv = |n: u8| scrypto_encode(&n).unwrap();
    let new = || Create { new: sv(1) };
    commit(
        &store,
        &[
            (
                10,
                substate_receipt(vec![
                    (package, 65, SubstateKey::Map(bp("B")), new()),
                    (package, 65, SubstateKey::Map(bp("A")), new()),
                    (package, 68, SubstateKey::Map(bp("B")), new()),
                ]),
            ),
            (
                11,
                substate_receipt(vec![(
                    package,
                    67,
                    SubstateKey::Map(bp("A")),
                    Update {
                        previous: sv(1),
                        new: sv(2),
                    },
                )]),
            ),
        ],
    );
    let touch = |v: u64, place: u32| {
        radixd_index_store::package_blueprint_touch_key(package.as_bytes(), v, place)
    };
    assert_eq!(
        store
            .scan_prefix(Table::PackageBlueprintTouch, package.as_bytes())
            .unwrap(),
        [
            (touch(10, 0), bp("B")),
            (touch(10, 1), bp("A")),
            (touch(11, 0), bp("A")),
        ]
    );
}
