#![allow(clippy::unwrap_used, reason = "test")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use radix_common::math::Decimal;
use radix_common::prelude::{EntityType, NodeId};
use radixd_index_store::{Batch, Store, Table, vault_balance_value, vault_history_key};

use super::{
    VaultDefinition, balance_at, bound_cursor, definitions, entry_defined, last_touch, pair,
    read_bound,
};

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

fn put(store: &Store, rows: Vec<(Table, Vec<u8>, Vec<u8>)>) {
    let mut batch = Batch::new(1, 1);
    for (t, k, v) in rows {
        batch.put(t, k, v);
    }
    store.commit(&batch).unwrap();
}

fn b64(json: &str) -> String {
    STANDARD.encode(json)
}

#[test]
fn cursors_read_as_from_base64_json_or_default() {
    let open = (i64::MAX, i64::MAX);
    assert_eq!(read_bound(None), Some(open));
    assert_eq!(read_bound(Some("")), Some(open));
    assert_eq!(read_bound(Some("!!")), None);
    assert_eq!(read_bound(Some(&b64(r#"{"sv":10,"id":3}"#))), Some((10, 3)));
    assert_eq!(
        read_bound(Some(&b64(r#"{"sv":"10"}"#))),
        Some((10, i64::MAX))
    );
    assert_eq!(read_bound(Some(&b64(r#"{"id":null}"#))), Some(open));
    // Halves to even, as Convert.ToInt64(double).
    assert_eq!(
        read_bound(Some(&b64(r#"{"sv":2.5,"id":3.5}"#))),
        Some((2, 4))
    );
    // A field that does not read makes the whole cursor the default.
    assert_eq!(read_bound(Some(&b64(r#"{"sv":10,"id":true}"#))), Some(open));
    assert_eq!(read_bound(Some(&b64(r#"{"sv":"x"}"#))), Some(open));
    assert_eq!(read_bound(Some(&b64("[1]"))), Some(open));
    assert_eq!(read_bound(Some(&b64("not json"))), Some(open));
    let d = VaultDefinition {
        version: 77,
        place: 2,
        resource: node(EntityType::GlobalFungibleResourceManager, 1),
        vault: node(EntityType::InternalFungibleVault, 2),
    };
    assert_eq!(read_bound(Some(&bound_cursor(&d))), Some((77, 2)));
}

#[test]
fn entries_touches_definitions_and_balances() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let locker = node(EntityType::GlobalAccountLocker, 1);
    let account = node(EntityType::GlobalAccount, 2);
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let key = pair(&locker, &account);
    let r = node(EntityType::GlobalFungibleResourceManager, 4);
    let (v1, v2, v3) = (
        node(EntityType::InternalFungibleVault, 5),
        node(EntityType::InternalFungibleVault, 6),
        node(EntityType::InternalFungibleVault, 7),
    );
    let def = |v: u64, p: u32, vault: &NodeId| {
        (
            Table::LockerVault,
            [&key[..], &v.to_be_bytes(), &p.to_be_bytes()].concat(),
            [r.as_bytes(), vault.as_bytes()].concat(),
        )
    };
    let touch = |v: u64| {
        (
            Table::LockerTouch,
            [&key[..], &v.to_be_bytes()].concat(),
            Vec::new(),
        )
    };
    let attos = |n: i64| Decimal::from(n).attos().to_le_bytes();
    put(
        &store,
        vec![
            (
                Table::LockerEntry,
                key.clone(),
                [&10u64.to_be_bytes()[..], kv.as_bytes()].concat(),
            ),
            def(10, 0, &v1),
            def(20, 0, &v2),
            def(20, 1, &v3),
            touch(10),
            touch(20),
            touch(30),
            (
                Table::VaultBalance,
                v1.as_bytes().to_vec(),
                vault_balance_value(attos(5), 30),
            ),
            (
                Table::VaultHistory,
                vault_history_key(v1.as_bytes(), 10),
                attos(1).to_vec(),
            ),
        ],
    );
    assert!(!entry_defined(&store, &key, 9).unwrap());
    assert!(entry_defined(&store, &key, 10).unwrap());
    assert!(!entry_defined(&store, &pair(&locker, &locker), 99).unwrap());
    assert_eq!(last_touch(&store, &key, 9).unwrap(), None);
    assert_eq!(last_touch(&store, &key, 25).unwrap(), Some(20));
    assert_eq!(last_touch(&store, &key, 99).unwrap(), Some(30));

    let open = (i64::MAX, i64::MAX);
    let order = |defs: Vec<VaultDefinition>| -> Vec<(u64, u32)> {
        defs.iter().map(|d| (d.version, d.place)).collect()
    };
    assert_eq!(
        order(definitions(&store, &key, 99, open, 10).unwrap()),
        vec![(20, 1), (20, 0), (10, 0)]
    );
    assert_eq!(
        order(definitions(&store, &key, 15, open, 10).unwrap()),
        vec![(10, 0)]
    );
    // The bound is inclusive, compared as a pair.
    assert_eq!(
        order(definitions(&store, &key, 99, (20, 0), 10).unwrap()),
        vec![(20, 0), (10, 0)]
    );
    assert_eq!(
        order(definitions(&store, &key, 99, (19, i64::MAX), 10).unwrap()),
        vec![(10, 0)]
    );
    assert_eq!(
        order(definitions(&store, &key, 99, (-1, 0), 10).unwrap()),
        vec![]
    );
    assert_eq!(definitions(&store, &key, 99, open, 2).unwrap().len(), 2);

    // From the history, else the current balance when written by then, else unknown.
    assert_eq!(
        balance_at(&store, &v1, 15).unwrap(),
        Some((Decimal::from(1), 10))
    );
    assert_eq!(
        balance_at(&store, &v1, 30).unwrap(),
        Some((Decimal::from(5), 30))
    );
    assert_eq!(balance_at(&store, &v2, 30).unwrap(), None);
}
