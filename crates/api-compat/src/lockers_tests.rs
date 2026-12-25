#![allow(clippy::unwrap_used, reason = "test")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use radix_common::math::Decimal;
use radix_common::prelude::{EntityType, NodeId};
use radixd_index_store::{Batch, Store, Table, vault_balance_value, versioned_key};

use super::{
    VaultDefinition, balance_at, bound_cursor, definition_order, definitions, entry_defined,
    last_touch, pair, read_bound, round_to_long,
};

use radixd_ledger_types::test_support::test_node as node;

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
                key.to_vec(),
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
                versioned_key(v1.as_bytes(), 10),
                attos(1).to_vec(),
            ),
        ],
    );
    assert!(!entry_defined(&store.view(), &key, 9).unwrap());
    assert!(entry_defined(&store.view(), &key, 10).unwrap());
    assert!(!entry_defined(&store.view(), &pair(&locker, &locker), 99).unwrap());
    assert_eq!(last_touch(&store.view(), &key, 9).unwrap(), None);
    assert_eq!(last_touch(&store.view(), &key, 25).unwrap(), Some(20));
    assert_eq!(last_touch(&store.view(), &key, 99).unwrap(), Some(30));

    let open = (i64::MAX, i64::MAX);
    let order = |defs: Vec<VaultDefinition>| -> Vec<(u64, u32)> {
        defs.iter().map(|d| (d.version, d.place)).collect()
    };
    assert_eq!(
        order(definitions(&store.view(), &key, 99, open, 10).unwrap()),
        vec![(20, 1), (20, 0), (10, 0)]
    );
    assert_eq!(
        order(definitions(&store.view(), &key, 15, open, 10).unwrap()),
        vec![(10, 0)]
    );
    // The bound is inclusive, compared as a pair.
    assert_eq!(
        order(definitions(&store.view(), &key, 99, (20, 0), 10).unwrap()),
        vec![(20, 0), (10, 0)]
    );
    assert_eq!(
        order(definitions(&store.view(), &key, 99, (19, i64::MAX), 10).unwrap()),
        vec![(10, 0)]
    );
    assert_eq!(
        order(definitions(&store.view(), &key, 99, (-1, 0), 10).unwrap()),
        vec![]
    );
    // Bounds no page gives: a place below zero, past any, and a version above the one asked.
    for (bound, expected) in [
        ((20, -1), vec![(10, 0)]),
        ((0, -1), vec![]),
        ((10, i64::MAX), vec![(10, 0)]),
        ((99, 0), vec![(10, 0)]),
    ] {
        let found = definitions(
            &store.view(),
            &key,
            if bound.0 == 99 { 15 } else { 99 },
            bound,
            10,
        );
        assert_eq!(order(found.unwrap()), expected, "{bound:?}");
    }
    assert_eq!(
        definitions(&store.view(), &key, 99, open, 2).unwrap().len(),
        2
    );

    // From the history, else the current balance when written by then, else unknown.
    assert_eq!(
        balance_at(&store.view(), &v1, 15).unwrap(),
        Some((Decimal::from(1), 10))
    );
    assert_eq!(
        balance_at(&store.view(), &v1, 30).unwrap(),
        Some((Decimal::from(5), 30))
    );
    assert_eq!(balance_at(&store.view(), &v2, 30).unwrap(), None);
}

/// Three entries one mainnet transaction (95 239 901) defined in one locker: the C# Gateway's
/// `touched-at` lists them (asked 129y2…, 129ex…, 12xrhem…) as 12xrhem…, 129y2…, 129ex…, the
/// order of their claim keys in the node's database (checked live, 2026-12-10).
#[test]
fn definition_order_follows_the_claim_keys_within_a_transaction() {
    let network = radix_common::network::NetworkDefinition::mainnet();
    let dec = radix_common::address::AddressBech32Decoder::new(&network);
    let id = |a: &str| NodeId(dec.validate_and_decode(a).unwrap().1.try_into().unwrap());
    let locker = id("locker_rdx1dppxlha2j2zfkkrl4kqjlsa0fjpehpnwcc8rnxy6ph4p0hqwy2ql6s");
    let asked = [
        "account_rdx129y2tc6s75x2kh28kae28zmst3rakqh9mapf7vlnfywcqqcf2jlqa3",
        "account_rdx129ex07wckqg2h00f4hzs6rrm6uyrhh6n4vz7stu748dcs9pvwavk2k",
        "account_rdx12xrhemqjhm32f5cupd9t7prxuqdan23gufmcvm5r5akvdwc0yhp5g2",
    ];
    let mut listed = asked.to_vec();
    listed.sort_by_key(|a| definition_order(95_239_901, &locker, &id(a)));
    assert_eq!(listed, [asked[2], asked[0], asked[1]]);
    // A later definition comes after, whatever its key.
    assert!(
        definition_order(95_239_901, &locker, &id(asked[1]))
            < definition_order(95_239_902, &locker, &id(asked[2]))
    );
}

#[test]
fn doubles_round_to_long_as_convert_to_int64_does() {
    assert_eq!(round_to_long(2.5), Some(2));
    assert_eq!(round_to_long(3.5), Some(4));
    assert_eq!(round_to_long(-2.5), Some(-2));
    // -2^63 is the lowest long; 2^63 is one past the highest, which no double below it reaches
    // closer than 1024.
    assert_eq!(round_to_long(-9_223_372_036_854_775_808.0), Some(i64::MIN));
    assert_eq!(round_to_long(9_223_372_036_854_775_808.0), None);
    assert_eq!(
        round_to_long(9_223_372_036_854_774_784.0),
        Some(9_223_372_036_854_774_784)
    );
    assert_eq!(round_to_long(-9_223_372_036_854_777_856.0), None);
    assert_eq!(round_to_long(f64::NAN), None);
    assert_eq!(round_to_long(f64::INFINITY), None);
    assert_eq!(round_to_long(f64::NEG_INFINITY), None);
}
