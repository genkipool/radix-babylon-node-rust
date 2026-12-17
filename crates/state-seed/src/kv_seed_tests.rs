#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::MINT_PLACE_UNKNOWN;
use radixd_ledger_types::{
    ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    LedgerTransactionReceipt, SubstateChangeAction,
};

use radixd_ingest::storage_order_place;

use super::{
    AUTHORIZED_DEPOSITORS, Dating, KV, METADATA, RESOURCE_PREFERENCES, apply, date_from_creations,
    receipt_writes,
};
use crate::pending::{Budget, Pending};

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

/// An entry holding `u8` `v`.
fn entry(v: u8) -> Vec<u8> {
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
                    fields: vec![ScryptoValue::U8 { value: v }],
                },
                unit(0),
            ],
        }],
    })
    .unwrap()
}

fn receipt(changes: Vec<(NodeId, u8, SubstateChangeAction)>) -> LedgerTransactionReceipt {
    let mut r = LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Failure,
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
    for (kv, key, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(kv)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(64))
            .or_insert_with(index_map_new)
            .insert(SubstateKey::Map(scrypto_encode(&key).unwrap()), change);
    }
    r
}

fn item(kv: &NodeId, key: u8) -> Vec<u8> {
    [kv.as_bytes(), &scrypto_encode(&key).unwrap()[..]].concat()
}

#[test]
fn a_receipt_s_writes_give_each_creation_its_place() {
    use SubstateChangeAction::{Create, Update};
    let a = node(EntityType::InternalKeyValueStore, 3);
    let b = node(EntityType::InternalKeyValueStore, 4);
    let r = receipt(vec![
        (a, 1, Create { new: entry(1) }),
        (
            a,
            2,
            Update {
                new: entry(2),
                previous: entry(1),
            },
        ),
        (a, 3, Create { new: entry(3) }),
        (b, 1, Create { new: entry(4) }),
    ]);
    let writes = receipt_writes(&KV, &r, 7).unwrap();
    assert_eq!(writes.len(), 4);
    assert_eq!(writes[&item(&a, 1)], Some(0));
    assert_eq!(writes[&item(&a, 2)], None);
    assert_eq!(writes[&item(&a, 3)], Some(1));
    assert_eq!(writes[&item(&b, 1)], Some(2));
    // Not an entry: the seed stops.
    let bad = receipt(vec![(a, 1, Create { new: vec![1] })]);
    assert!(receipt_writes(&KV, &bad, 7).is_err());
}

#[test]
fn the_first_write_found_back_is_the_last_and_a_creation_the_first_sighting() {
    let fresh = |leaf| Dating {
        leaf,
        last: None,
        first: None,
    };
    let mut d = fresh(50);
    // A write after the leaf is not this entry's state.
    apply(&mut d, 60, Some(0));
    assert_eq!((d.last, d.first), (None, None));
    apply(&mut d, 40, None);
    assert_eq!((d.last, d.first), (Some(40), None));
    // An earlier write does not move the last one; a creation gives the first sighting.
    apply(&mut d, 30, Some(2));
    assert_eq!((d.last, d.first), (Some(40), Some((30, 2))));
    apply(&mut d, 20, Some(5));
    assert_eq!(d.first, Some((30, 2)));
    // At the leaf itself.
    let mut d = fresh(50);
    apply(&mut d, 50, Some(1));
    assert_eq!((d.last, d.first), (Some(50), Some((50, 1))));
}

#[test]
fn unknown_places_follow_the_key_s_hash() {
    assert_eq!(storage_order_place(3, MINT_PLACE_UNKNOWN, b"x"), 3);
    let k = scrypto_encode(&1u8).unwrap();
    let h = radix_common::crypto::hash(&k);
    assert_eq!(
        storage_order_place(MINT_PLACE_UNKNOWN, MINT_PLACE_UNKNOWN, &k),
        u32::from_be_bytes(h.0[..4].try_into().unwrap())
    );
    // Stokenet's keys 0..4 first seen together, in the Gateway's order (newest id first).
    let mut keys: Vec<u8> = (0..5).collect();
    keys.sort_by_key(|n| {
        std::cmp::Reverse(storage_order_place(
            MINT_PLACE_UNKNOWN,
            MINT_PLACE_UNKNOWN,
            &scrypto_encode(&u64::from(*n)).unwrap(),
        ))
    });
    assert_eq!(keys, [2, 3, 0, 4, 1]);
}

#[test]
fn metadata_writes_are_read_from_the_metadata_partition_of_global_entities() {
    use SubstateChangeAction::{Create, Update};
    let account = node(EntityType::GlobalAccount, 3);
    // A metadata entry: `VersionedMetadataEntry::V1(MetadataValue::U8(v))`.
    let meta = |v: u8| {
        let unit = |d| ScryptoValue::Enum {
            discriminator: d,
            fields: vec![],
        };
        let value = ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![ScryptoValue::Enum {
                discriminator: 2,
                fields: vec![ScryptoValue::U8 { value: v }],
            }],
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
    };
    let mut r = receipt(vec![]);
    let entries = r
        .state_changes
        .substate_level_changes
        .by_node_id
        .entry(account)
        .or_insert_with(index_map_new)
        .entry(PartitionNumber(2))
        .or_insert_with(index_map_new);
    let name = |s: &str| scrypto_encode(s).unwrap();
    entries.insert(
        SubstateKey::Map(name("a")),
        Update {
            new: meta(1),
            previous: meta(0),
        },
    );
    entries.insert(SubstateKey::Map(name("b")), Create { new: meta(2) });
    let writes = receipt_writes(&METADATA, &r, 7).unwrap();
    let item = |s: &str| [account.as_bytes(), &name(s)[..]].concat();
    assert_eq!(writes.len(), 2);
    assert_eq!(writes[&item("a")], None);
    assert_eq!(writes[&item("b")], Some(0));
    // The key-value collection does not read them.
    assert!(receipt_writes(&KV, &r, 7).unwrap().is_empty());
}

#[test]
fn every_write_to_an_account_s_rules_gives_its_place_and_dates_its_last_write() {
    use SubstateChangeAction::{Create, Delete, Update};
    let account = node(EntityType::GlobalAccount, 3);
    let mut r = receipt(vec![]);
    let key = |n: u8| scrypto_encode(&n).unwrap();
    // A single-versioned value (`V1(v)`), as accounts store their rules.
    let entry = |v: u8| {
        let unit = |d| ScryptoValue::Enum {
            discriminator: d,
            fields: vec![],
        };
        let value = ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![ScryptoValue::U8 { value: v }],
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
    };
    for (partition, n, change) in [
        (
            66,
            1,
            Update {
                new: entry(1),
                previous: entry(0),
            },
        ),
        (67, 2, Create { new: entry(2) }),
        (66, 3, Create { new: entry(3) }),
        // Deleted outright: not a write the Gateway sees.
        (66, 4, Delete { previous: entry(4) }),
    ] {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(account)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(partition))
            .or_insert_with(index_map_new)
            .insert(SubstateKey::Map(key(n)), change);
    }
    let item = |n: u8| [account.as_bytes(), &key(n)[..]].concat();
    let preferences = receipt_writes(&RESOURCE_PREFERENCES, &r, 7).unwrap();
    assert_eq!(preferences.len(), 2);
    // An update is a write like a creation: both give their place, in the receipt's order.
    assert_eq!(preferences[&item(1)], Some(0));
    assert_eq!(preferences[&item(3)], Some(1));
    let depositors = receipt_writes(&AUTHORIZED_DEPOSITORS, &r, 7).unwrap();
    assert_eq!(depositors.len(), 1);
    assert_eq!(depositors[&item(2)], Some(0));
    // Read back from a later leaf, the newest write found is both the last write and the
    // place the Gateway orders by.
    let mut d = Dating {
        leaf: 9,
        last: None,
        first: None,
    };
    apply(&mut d, 7, preferences[&item(1)]);
    apply(&mut d, 5, Some(4));
    assert_eq!((d.last, d.first), (Some(7), Some((7, 0))));
}

#[test]
fn a_key_the_scan_did_not_date_is_dated_by_its_entity_s_creation_receipt() {
    // All in memory, all on disk, and split between them: the same datings.
    for budget in [usize::MAX, 0, 300] {
        dated_by_creation_within(budget);
    }
}

fn dated_by_creation_within(budget: usize) {
    use SubstateChangeAction::{Create, Update};
    let dir = tempfile::tempdir().unwrap();
    let store = radixd_index_store::Store::open(dir.path(), false).unwrap();
    let budget = Budget::new(budget);
    let a = node(EntityType::InternalKeyValueStore, 3);
    let b = node(EntityType::InternalKeyValueStore, 4);
    let c = node(EntityType::InternalKeyValueStore, 5);
    let open = |leaf| Dating {
        leaf,
        last: Some(leaf),
        first: None,
    };
    let mut pending = Pending::new(&store, &budget, 1).unwrap();
    for (key, dating) in [
        // Created by its entity's creation: dated there, with its place.
        (item(&a, 2), open(50)),
        // Only updated there: still unknown.
        (item(&a, 1), open(50)),
        // Its leaf is older than the creation found: not that entity's key's history.
        (item(&b, 1), open(5)),
        // Already dated: left alone.
        (
            item(&a, 3),
            Dating {
                leaf: 50,
                last: Some(50),
                first: Some((40, 7)),
            },
        ),
        // No creation known.
        (item(&c, 1), open(50)),
    ] {
        pending.insert(key, dating).unwrap();
    }
    let creation = receipt(vec![
        (
            a,
            1,
            Update {
                new: entry(2),
                previous: entry(1),
            },
        ),
        (b, 1, Create { new: entry(4) }),
        (a, 2, Create { new: entry(3) }),
        // Creates the key already dated too: that dating stands.
        (a, 3, Create { new: entry(5) }),
    ]);
    let mut reads = Vec::new();
    let found = date_from_creations(
        &KV,
        &mut pending,
        Pending::new(&store, &budget, 2).unwrap(),
        |entity| Ok((entity != c.as_bytes()).then_some(10)),
        |version| {
            reads.push(version);
            Ok(Some(creation.clone()))
        },
    )
    .unwrap();
    assert_eq!(found, 1);
    assert!(
        (1..=2).contains(&reads.len()) && reads.iter().all(|v| *v == 10),
        "each creation receipt is read once per place its entries wait in: {reads:?}"
    );
    let mut first = |key: Vec<u8>| pending.update(&key, |d| d.first).unwrap().unwrap();
    assert_eq!(first(item(&a, 2)), Some((10, 0)));
    assert_eq!(first(item(&a, 1)), None);
    assert_eq!(first(item(&b, 1)), None);
    assert_eq!(first(item(&a, 3)), Some((40, 7)));
    assert_eq!(first(item(&c, 1)), None);
    // A pruned creation receipt dates nothing.
    let mut later = Pending::new(&store, &budget, 3).unwrap();
    later.insert(item(&a, 2), open(50)).unwrap();
    let by_creation = Pending::new(&store, &budget, 4).unwrap();
    let none =
        date_from_creations(&KV, &mut later, by_creation, |_| Ok(Some(10)), |_| Ok(None)).unwrap();
    assert_eq!(none, 0);
}

#[test]
fn a_dating_comes_back_from_its_bytes_and_bad_bytes_are_refused() {
    use crate::pending::Spill;
    for last in [None, Some(7)] {
        for first in [None, Some((3, 9))] {
            let d = Dating {
                leaf: 11,
                last,
                first,
            };
            let back = Dating::from_bytes(&d.to_bytes()).unwrap();
            assert_eq!(
                (back.leaf, back.last, back.first),
                (d.leaf, d.last, d.first)
            );
        }
    }
    let leaf = 11u64.to_be_bytes();
    for bad in [
        &leaf[..7],
        &leaf[..],
        &[&leaf[..], &[2]].concat()[..],
        &[&leaf[..], &[1, 0]].concat()[..],
        &[&leaf[..], &[0]].concat()[..],
        &[&leaf[..], &[0, 2]].concat()[..],
        &[&leaf[..], &[0, 1, 0, 0]].concat()[..],
    ] {
        assert!(Dating::from_bytes(bad).is_none(), "{bad:?}");
    }
}
