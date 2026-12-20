#![allow(clippy::unwrap_used, reason = "test")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radix_engine_interface::blueprints::account::ResourcePreference;
use radix_engine_interface::blueprints::resource::ResourceOrNonFungible;
use radixd_index_store::{Batch, Store, Table, first_seen_order_key, kv_entry_value};

use super::{
    Rule, Rules, depositor_item, offset_cursor, page_bounds, preference_item, read_offset,
    rules_at, rules_page,
};
use crate::model::LedgerState;

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

fn resource(n: u8) -> ResourceAddress {
    ResourceAddress::new_or_panic(node(EntityType::GlobalFungibleResourceManager, n).0)
}

fn key(n: u8) -> Vec<u8> {
    scrypto_encode(&resource(n)).unwrap()
}

fn allowed() -> Vec<u8> {
    scrypto_encode(&ResourcePreference::Allowed).unwrap()
}

/// Writes to `account`'s resource preferences: (resource, version, place, value).
fn write(rows: &mut Batch, account: &NodeId, writes: &[(u8, u64, u32, Option<Vec<u8>>)]) {
    for (n, version, place, value) in writes {
        rows.put(
            Table::ResourcePreferenceOrder,
            first_seen_order_key(account.as_bytes(), *version, *place, &key(*n)),
            Vec::new(),
        );
        rows.put(
            Table::ResourcePreferenceEntry,
            [account.as_bytes(), &key(*n)[..], &version.to_be_bytes()[..]].concat(),
            kv_entry_value(value.as_deref(), false),
        );
    }
}

/// An account whose preferences are: 1 at 10 (place 0), 2 at 10 (place 1), 3 at 12, 1
/// again at 15, 2 removed at 20, 4 at 30; and another account with 5 at 11.
fn store(dir: &std::path::Path) -> (Store, NodeId) {
    let store = Store::open(dir, false).unwrap();
    let account = node(EntityType::GlobalAccount, 3);
    let other = node(EntityType::GlobalAccount, 4);
    let mut rows = Batch::new(1, 40);
    let a = Some(allowed());
    write(
        &mut rows,
        &account,
        &[
            (1, 10, 0, a.clone()),
            (2, 10, 1, a.clone()),
            (3, 12, 0, a.clone()),
            (1, 15, 0, a.clone()),
            (2, 20, 0, None),
            (4, 30, 0, a.clone()),
        ],
    );
    write(&mut rows, &other, &[(5, 11, 0, a)]);
    store.commit(&rows).unwrap();
    (store, account)
}

fn order(rules: &[Rule]) -> Vec<(Vec<u8>, u64)> {
    rules
        .iter()
        .map(|r| (r.key.clone(), r.last_updated))
        .collect()
}

#[test]
fn entries_holding_a_value_are_read_by_their_last_write_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let (store, account) = store(dir.path());
    let at = |v| order(&rules_at(&store, Rules::ResourcePreferences, &account, v).unwrap());
    // Two written together: the later write first.
    assert_eq!(at(10), vec![(key(2), 10), (key(1), 10)]);
    assert_eq!(at(12), vec![(key(3), 12), (key(2), 10), (key(1), 10)]);
    // A rewrite puts it first again; its earlier write is passed over.
    assert_eq!(at(15), vec![(key(1), 15), (key(3), 12), (key(2), 10)]);
    // A removal takes it out.
    assert_eq!(at(20), vec![(key(1), 15), (key(3), 12)]);
    assert_eq!(at(40), vec![(key(4), 30), (key(1), 15), (key(3), 12)]);
    assert!(at(9).is_empty());
    // The other account's entries and the other collection are apart.
    assert!(
        rules_at(&store, Rules::AuthorizedDepositors, &account, 40)
            .unwrap()
            .is_empty()
    );
    let values = rules_at(&store, Rules::ResourcePreferences, &account, 40).unwrap();
    assert!(values.iter().all(|r| r.value == allowed()));
}

#[test]
fn reads_past_a_chunk_of_rows_give_each_entry_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let account = node(EntityType::GlobalAccount, 3);
    let mut rows = Batch::new(1, 10_000);
    let writes: Vec<_> = (1..=5000u64)
        .map(|v| (u8::try_from(v % 3).unwrap() + 1, v, 0, Some(allowed())))
        .collect();
    write(&mut rows, &account, &writes);
    store.commit(&rows).unwrap();
    let got = order(&rules_at(&store, Rules::ResourcePreferences, &account, 10_000).unwrap());
    assert_eq!(got, vec![(key(3), 5000), (key(2), 4999), (key(1), 4998)]);
    let got = order(&rules_at(&store, Rules::ResourcePreferences, &account, 4).unwrap());
    assert_eq!(got, vec![(key(2), 4), (key(1), 3), (key(3), 2)]);
}

#[test]
fn cursors_are_read_as_the_gateway_reads_its_offset_cursor() {
    let b64 = |s: &str| STANDARD.encode(s);
    assert_eq!(read_offset(None), Some(0));
    assert_eq!(read_offset(Some("")), Some(0));
    assert_eq!(read_offset(Some("  ")), Some(0));
    assert_eq!(read_offset(Some(&b64(r#"{"o":5}"#))), Some(5));
    assert_eq!(read_offset(Some(&offset_cursor(200))), Some(200));
    assert_eq!(offset_cursor(100), b64(r#"{"o":100}"#));
    // Base64 that is not an offset cursor reads as none.
    for odd in [
        r#"{"x":5}"#,
        "[1]",
        "not json",
        r#"{"o":4294967296}"#,
        r#"{"o":1.5}"#,
    ] {
        assert_eq!(read_offset(Some(&b64(odd))), Some(0), "{odd}");
    }
    assert_eq!(read_offset(Some(&b64(r#"{"o":"7"}"#))), Some(7));
    assert_eq!(read_offset(Some(&b64(r#"{"o":-3}"#))), Some(-3));
    // .NET leaves whitespace out of base64; it wants the padding.
    let spaced = format!(" {} ", b64(r#"{"o":5}"#));
    assert_eq!(read_offset(Some(&spaced)), Some(5));
    assert_eq!(read_offset(Some("zz")), None);
    assert_eq!(read_offset(Some("AAA")), None);
    assert_eq!(read_offset(Some("AAAA")), Some(0));
}

#[test]
fn pages_are_cut_as_the_gateway_s_array_slice() {
    // (offset, limit, total) -> (start, end, total_count, next offset)
    let cut = |o, l, t| {
        let (s, e, c, next) = page_bounds(o, l, t);
        (s, e, c, next.map(|n| read_offset(Some(&n)).unwrap()))
    };
    assert_eq!(cut(0, 100, 3), (0, 3, 3, None));
    assert_eq!(cut(0, 2, 3), (0, 2, 3, Some(2)));
    assert_eq!(cut(2, 2, 3), (2, 3, 3, None));
    // Nothing on the page: the count is 0 too.
    assert_eq!(cut(3, 2, 3), (0, 0, 0, None));
    assert_eq!(cut(0, 100, 0), (0, 0, 0, None));
    // An offset below 0 is cut at the first entry.
    assert_eq!(cut(-1, 2, 3), (0, 1, 3, Some(1)));
    // Nothing on it either, yet a cursor: `offset + limit` is below the count, 0.
    assert_eq!(cut(-5, 2, 3), (0, 0, 0, Some(-3)));
    // C# adds in 32 bits: past i32::MAX the sums wrap, and the page is empty.
    let (s, e, c, next) = cut(i32::MAX - 1, 100, 3);
    assert_eq!((s, e, c), (0, 0, 0));
    assert_eq!(next, Some((i32::MAX - 1).wrapping_add(100)));
}

#[test]
fn a_page_holds_its_slice_and_an_untouched_account_none() {
    let dir = tempfile::tempdir().unwrap();
    let (store, account) = store(dir.path());
    let state = LedgerState {
        network: "mainnet".into(),
        state_version: 40,
        proposer_round_timestamp: "t".into(),
        epoch: 1,
        round: 1,
    };
    let page = rules_page(
        &store,
        (Rules::ResourcePreferences, Some(&account)),
        "acc".into(),
        state.clone(),
        (1, 1),
        |r| Ok(r.last_updated),
    )
    .unwrap();
    assert_eq!(page.items, vec![15]);
    assert_eq!(page.total_count, 3);
    assert_eq!(page.next_cursor, Some(offset_cursor(2)));
    let page = rules_page(
        &store,
        (Rules::ResourcePreferences, None),
        "acc".into(),
        state,
        (0, 100),
        |r| Ok(r.last_updated),
    )
    .unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.total_count, 0);
    assert_eq!(page.next_cursor, None);
}

#[test]
fn items_are_written_as_the_gateway_writes_them() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let address = enc.encode(resource(1).as_node_id().as_bytes()).unwrap();
    let rule = |key: Vec<u8>, value: Vec<u8>| Rule {
        key,
        last_updated: 7,
        value,
    };
    let disallowed = scrypto_encode(&ResourcePreference::Disallowed).unwrap();
    let item = preference_item(&enc, &rule(key(1), disallowed)).unwrap();
    assert_eq!(
        serde_json::to_value(&item).unwrap(),
        serde_json::json!({"resource_address": address,
            "resource_preference_rule": "Disallowed", "last_updated_at_state_version": 7})
    );
    let item = preference_item(&enc, &rule(key(1), allowed())).unwrap();
    assert_eq!(item.resource_preference_rule, "Allowed");
    let unit = scrypto_encode(&()).unwrap();
    let badge = scrypto_encode(&ResourceOrNonFungible::Resource(resource(1))).unwrap();
    let item = depositor_item(&enc, &rule(badge, unit.clone())).unwrap();
    assert_eq!(
        serde_json::to_value(&item).unwrap(),
        serde_json::json!({"badge_type": "ResourceBadge", "resource_address": address,
            "last_updated_at_state_version": 7})
    );
    let nf = ResourceAddress::new_or_panic(node(EntityType::GlobalNonFungibleResourceManager, 2).0);
    let id = NonFungibleGlobalId::new(nf, NonFungibleLocalId::integer(1));
    let badge = scrypto_encode(&ResourceOrNonFungible::NonFungible(id)).unwrap();
    let item = depositor_item(&enc, &rule(badge, unit)).unwrap();
    assert_eq!(
        serde_json::to_value(&item).unwrap(),
        serde_json::json!({"badge_type": "NonFungibleBadge",
            "resource_address": enc.encode(nf.as_node_id().as_bytes()).unwrap(),
            "non_fungible_id": "#1#", "last_updated_at_state_version": 7})
    );
    // A key that is not the collection's does not read.
    assert!(preference_item(&enc, &rule(vec![0], allowed())).is_err());
    assert!(depositor_item(&enc, &rule(key(1), vec![])).is_err());
}
