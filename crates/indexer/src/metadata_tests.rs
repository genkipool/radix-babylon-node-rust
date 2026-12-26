#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::object_modules::metadata::MetadataValue;
use radixd_index_store::{
    PLACE_UNKNOWN, Rows, Store, Table, decode_first_seen, decode_kv_entry, first_seen_order_key,
};
use radixd_ingest::{Ancestry, METADATA_PARTITION};
use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::stretch_batch;

pub(crate) use radixd_ledger_types::test_support::test_node as node;
use radixd_ledger_types::test_support::{add_change, empty_receipt};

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
pub(crate) fn receipt(
    changes: Vec<(NodeId, &str, SubstateChangeAction)>,
) -> LedgerTransactionReceipt {
    let mut r = empty_receipt();
    for (entity, name, change) in changes {
        add_change(
            &mut r,
            (
                entity,
                METADATA_PARTITION,
                SubstateKey::Map(key(name)),
                change,
            ),
        );
    }
    r
}

pub(crate) fn commit(store: &Store, receipts: &[(u64, LedgerTransactionReceipt)]) {
    store
        .commit(&stretch_batch(receipts, &mut crate::tests::owning_all(receipts), store).unwrap())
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
        decode_first_seen(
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
        first_seen_order_key(
            a.as_bytes(),
            10,
            radixd_ingest::storage_order_place(PLACE_UNKNOWN, PLACE_UNKNOWN, &k),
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
            add_change(
                &mut r,
                (
                    *n,
                    0,
                    SubstateKey::Field(0),
                    Create {
                        new: scrypto_encode(&()).unwrap(),
                    },
                ),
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

#[test]
fn an_update_to_a_key_the_index_never_saw_is_its_first_sighting() {
    // An index that starts after the key was made (seeded mid-chain) first sees it at an
    // update; the Gateway defines a key at any write to it, not only at its creation.
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let c = node(EntityType::GlobalAccount, 5);
    let update = Update {
        new: stored(Some(2)),
        previous: stored(Some(1)),
    };
    commit(&store, &[(50, receipt(vec![(c, "late", update)]))]);
    let row = store
        .lookup(
            Table::MetadataKey,
            &[c.as_bytes(), &key("late")[..]].concat(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(decode_first_seen(&row), Some((50, 0)));
    let orders = store
        .scan_prefix(Table::MetadataKeyOrder, c.as_bytes())
        .unwrap();
    assert_eq!(orders.len(), 1);
}

#[test]
fn a_removal_the_count_never_had_is_refused_not_counted_below_zero() {
    // An index started mid-chain without its seed sees a value removed that it never counted:
    // its count would go below zero, so the stretch is refused instead of storing a wrong count.
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let c = node(EntityType::GlobalAccount, 6);
    let emptied = Update {
        new: stored(None),
        previous: stored(Some(1)),
    };
    let err = stretch_batch(
        &[(50, receipt(vec![(c, "late", emptied)]))],
        &mut Ancestry::default(),
        &store,
    )
    .unwrap_err();
    match err {
        crate::IndexError::Store(50, why) => assert!(why.ends_with("below zero"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_counted_rule_counts_in_its_collection_s_table() {
    use crate::maps::KeyRule;
    for rule in [KeyRule::Kv, KeyRule::Metadata] {
        assert_eq!(rule.tables().count, Some(rule.count_table()), "{rule:?}");
    }
}
