#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radixd_index_store::{
    Batch, Store, Table, first_seen_order_key, first_seen_value, kv_entry_value,
};
use serde_json::json;

use super::{count_at, keys_page, keys_page_reading, kv_known, read_entries};

const HASH: SchemaHash = SchemaHash(Hash([9; 32]));

use radixd_ledger_types::test_support::test_node as node;

fn key(n: u8) -> Vec<u8> {
    scrypto_encode(&n).unwrap()
}

/// A store of `u8` keys and values: key 1 first seen at 10 (place 0) holding 1, then 2 at 20;
/// key 2 at 10 (place 1) holding 3, emptied at 15; key 3 at 12 holding 4, locked; key 4 at 30
/// holding 5.
fn store(dir: &std::path::Path) -> (Store, NodeId) {
    let store = Store::open(dir, false).unwrap();
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let (type_id, schema) = generate_full_schema_from_single_type::<u8, ScryptoCustomSchema>();
    let sub = GenericSubstitution::Local(ScopedTypeId(HASH, type_id));
    let mut rows = Batch::new(1, 40);
    rows.put(
        Table::KvType,
        kv.as_bytes().to_vec(),
        scrypto_encode(&(sub.clone(), sub)).unwrap(),
    );
    rows.put(
        Table::Schema,
        [kv.as_bytes(), &HASH.0.0[..]].concat(),
        scrypto_encode(&schema).unwrap(),
    );
    for (n, first, place) in [(1, 10, 0), (2, 10, 1), (3, 12, 0), (4, 30, 0)] {
        let item = [kv.as_bytes(), &key(n)[..]].concat();
        rows.put(Table::KvKey, item, first_seen_value(first, place));
        rows.put(
            Table::KvKeyOrder,
            first_seen_order_key(kv.as_bytes(), first, place, &key(n)),
            Vec::new(),
        );
    }
    for (n, version, value, locked) in [
        (1, 10, Some(1u8), false),
        (1, 20, Some(2), false),
        (2, 10, Some(3), false),
        (2, 15, None, false),
        (3, 12, Some(4), true),
        (4, 30, Some(5), false),
    ] {
        let value = value.map(|v| scrypto_encode(&v).unwrap());
        rows.put(
            Table::KvEntry,
            [kv.as_bytes(), &key(n)[..], &u64::to_be_bytes(version)[..]].concat(),
            kv_entry_value(value.as_deref(), locked),
        );
    }
    for (version, count) in [(10u64, 2u64), (12, 3), (15, 2), (30, 3)] {
        rows.put(
            Table::KvCount,
            [kv.as_bytes(), &version.to_be_bytes()[..]].concat(),
            count.to_be_bytes().to_vec(),
        );
    }
    store.commit(&rows).unwrap();
    (store, kv)
}

fn enc() -> AddressBech32Encoder {
    AddressBech32Encoder::new(&NetworkDefinition::mainnet())
}

/// A page's keys (their `u8`) and last updates.
fn page(
    store: &Store,
    kv: &NodeId,
    at: u64,
    cursor: Option<&str>,
    limit: usize,
) -> (u64, Vec<(String, u64)>, Option<String>) {
    let (total, items, next) = keys_page(&store.view(), &enc(), kv, at, (cursor, limit)).unwrap();
    let items = items
        .into_iter()
        .map(|i| (i.key.raw_hex, i.last_updated_at_state_version))
        .collect();
    (total, items, next)
}

fn hex_key(n: u8) -> String {
    hex::encode(key(n))
}

#[test]
fn keys_come_newest_first_without_emptied_ones_with_the_count_then() {
    let dir = tempfile::tempdir().unwrap();
    let (store, kv) = store(dir.path());
    assert_eq!(
        page(&store, &kv, 20, None, 100),
        (2, vec![(hex_key(3), 12), (hex_key(1), 20)], None)
    );
    // Before key 2 was emptied it is listed, after key 1 in its transaction.
    assert_eq!(
        page(&store, &kv, 12, None, 100),
        (
            3,
            vec![(hex_key(3), 12), (hex_key(2), 10), (hex_key(1), 10)],
            None
        )
    );
    // Before any write: no keys, count 0.
    assert_eq!(page(&store, &kv, 5, None, 100), (0, vec![], None));
    let (_, items, _) = keys_page(&store.view(), &enc(), &kv, 40, (None, 100)).unwrap();
    assert_eq!(
        items[0].key.programmatic_json,
        json!({"kind": "U8", "value": "4"})
    );
}

#[test]
fn a_cursor_carries_on_where_the_page_ended() {
    let dir = tempfile::tempdir().unwrap();
    let (store, kv) = store(dir.path());
    let (total, items, next) = page(&store, &kv, 40, None, 1);
    assert_eq!((total, items), (3, vec![(hex_key(4), 30)]));
    let (_, items, next) = page(&store, &kv, 40, next.as_deref(), 1);
    assert_eq!(items, vec![(hex_key(3), 12)]);
    let (_, items, next) = page(&store, &kv, 40, next.as_deref(), 1);
    assert_eq!((items, next), (vec![(hex_key(1), 20)], None));
    for bad in ["zz", "", "02", &format!("02{}", "00".repeat(13)), "0000"] {
        // Not one of this route's: the first page.
        assert_eq!(
            page(&store, &kv, 40, Some(bad), 1),
            page(&store, &kv, 40, None, 1),
            "{bad}"
        );
    }
}

#[test]
fn entries_come_once_each_in_the_order_asked_with_their_lock() {
    let dir = tempfile::tempdir().unwrap();
    let (store, kv) = store(dir.path());
    let asked: Vec<Vec<u8>> = [3, 1, 2, 3, 9].map(key).to_vec();
    let got: Vec<(String, String, u64, bool)> =
        read_entries(&store.view(), &enc(), &kv, &asked, 20)
            .unwrap()
            .into_iter()
            .map(|e| {
                (
                    e.key.raw_hex,
                    e.value.raw_hex,
                    e.last_updated_at_state_version,
                    e.is_locked,
                )
            })
            .collect();
    let value = |v: u8| hex::encode(scrypto_encode(&v).unwrap());
    assert_eq!(
        got,
        vec![
            (hex_key(3), value(4), 12, true),
            (hex_key(1), value(2), 20, false),
        ]
    );
    // At 11: key 3 not written yet, key 2 still holding.
    let at_11 = read_entries(&store.view(), &enc(), &kv, &asked, 11).unwrap();
    assert_eq!(
        at_11
            .iter()
            .map(|e| e.key.raw_hex.clone())
            .collect::<Vec<_>>(),
        [hex_key(1), hex_key(2)]
    );
}

#[test]
fn a_store_is_known_by_its_types_and_counted_at_a_version() {
    let dir = tempfile::tempdir().unwrap();
    let (store, kv) = store(dir.path());
    assert!(kv_known(&store.view(), &kv).unwrap());
    assert!(!kv_known(&store.view(), &node(EntityType::InternalKeyValueStore, 4)).unwrap());
    let counts: Vec<u64> = [9, 10, 14, 15, 29, 30, 99]
        .map(|at| count_at(&store.view(), &kv, at).unwrap())
        .to_vec();
    assert_eq!(counts, [0, 2, 3, 2, 2, 3, 3]);
    // Another store's count is not this one's.
    assert_eq!(
        count_at(
            &store.view(),
            &node(EntityType::InternalKeyValueStore, 4),
            99
        )
        .unwrap(),
        0
    );
}

#[test]
fn a_page_longer_than_one_index_read_holds_each_key_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let kv = node(EntityType::InternalKeyValueStore, 6);
    let (type_id, schema) = generate_full_schema_from_single_type::<u16, ScryptoCustomSchema>();
    let sub = GenericSubstitution::Local(ScopedTypeId(HASH, type_id));
    let mut rows = Batch::new(1, 1);
    rows.put(
        Table::KvType,
        kv.as_bytes().to_vec(),
        scrypto_encode(&(sub.clone(), sub)).unwrap(),
    );
    rows.put(
        Table::Schema,
        [kv.as_bytes(), &HASH.0.0[..]].concat(),
        scrypto_encode(&schema).unwrap(),
    );
    // 300 keys, key n first seen at 100 + n, each holding a value.
    for n in 0..300u16 {
        let k = scrypto_encode(&n).unwrap();
        let v = 100 + u64::from(n);
        rows.put(
            Table::KvKeyOrder,
            first_seen_order_key(kv.as_bytes(), v, 0, &k),
            Vec::new(),
        );
        rows.put(
            Table::KvEntry,
            [kv.as_bytes(), &k[..], &v.to_be_bytes()[..]].concat(),
            kv_entry_value(Some(&k), false),
        );
    }
    store.commit(&rows).unwrap();
    let (_, items, next) = keys_page(&store.view(), &enc(), &kv, 1000, (None, 1000)).unwrap();
    let versions: Vec<u64> = items
        .iter()
        .map(|i| i.last_updated_at_state_version)
        .collect();
    assert_eq!(versions, (100..400).rev().collect::<Vec<u64>>());
    assert_eq!(next, None);
}

#[test]
fn the_read_limit_ends_a_page_with_a_cursor_past_the_last_key_read() {
    let dir = tempfile::tempdir().unwrap();
    let (store, kv) = store(dir.path());
    let read = |cursor: Option<&str>, limit| {
        let (_, items, next) =
            keys_page_reading(&store.view(), &enc(), &kv, 20, (cursor, 100), limit).unwrap();
        let items: Vec<String> = items.into_iter().map(|i| i.key.raw_hex).collect();
        (items, next)
    };
    // Newest first: 4 (first seen at 30, no entry at 20, still read), 3, 2 (emptied at 15), 1.
    // Two read a page: the page ends past the last one read.
    let (items, next) = read(None, 2);
    assert_eq!(items, vec![hex_key(3)]);
    let (items, next) = read(next.as_deref(), 2);
    assert_eq!(items, vec![hex_key(1)]);
    let (items, next) = read(next.as_deref(), 2);
    assert_eq!((items, next), (vec![], None));
    // One read: key 4 has no entry then, so no row ends the page and no cursor follows (as the
    // Gateway's query drops it).
    assert_eq!(read(None, 1), (vec![], None));
    // Three read: the last one read is key 2, emptied by then: left out, the cursor past it.
    let (items, next) = read(None, 3);
    assert_eq!(items, vec![hex_key(3)]);
    assert_eq!(read(next.as_deref(), 3), (vec![hex_key(1)], None));
}
