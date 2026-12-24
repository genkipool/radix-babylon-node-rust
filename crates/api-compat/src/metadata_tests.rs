#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radix_engine_interface::object_modules::metadata::MetadataValue;
use radixd_index_store::{
    Batch, Store, Table, first_seen_order_key, first_seen_value, kv_entry_value,
};
use serde_json::json;

use super::{Lookup, lookup, metadata_page, metadata_page_reading, pre_allocated_page};

use radixd_ledger_types::test_support::test_node as node;

fn key(name: &str) -> Vec<u8> {
    scrypto_encode(&name.to_string()).unwrap()
}

fn enc() -> AddressBech32Encoder {
    AddressBech32Encoder::new(&NetworkDefinition::mainnet())
}

/// An account created at 5 with: `name` first seen at 10 (place 0) holding "a", then "b" at
/// 20; `icon_url` at 10 (place 1) holding "x", emptied at 15; `tags` at 12 holding ["t"],
/// locked; `info` at 30 holding "i".
fn store(dir: &std::path::Path) -> (Store, NodeId) {
    let store = Store::open(dir, false).unwrap();
    let entity = node(EntityType::GlobalAccount, 3);
    let mut rows = Batch::new(1, 40);
    rows.put(
        Table::GlobalEntity,
        entity.as_bytes().to_vec(),
        5u64.to_be_bytes().to_vec(),
    );
    for (name, first, place) in [
        ("name", 10, 0),
        ("icon_url", 10, 1),
        ("tags", 12, 0),
        ("info", 30, 0),
    ] {
        rows.put(
            Table::MetadataKey,
            [entity.as_bytes(), &key(name)[..]].concat(),
            first_seen_value(first, place),
        );
        rows.put(
            Table::MetadataKeyOrder,
            first_seen_order_key(entity.as_bytes(), first, place, &key(name)),
            Vec::new(),
        );
    }
    let text = |s: &str| Some(MetadataValue::String(s.into()));
    for (name, version, value, locked) in [
        ("name", 10, text("a"), false),
        ("name", 20, text("b"), false),
        ("icon_url", 10, text("x"), false),
        ("icon_url", 15, None, false),
        (
            "tags",
            12,
            Some(MetadataValue::StringArray(vec!["t".into()])),
            true,
        ),
        ("info", 30, text("i"), false),
    ] {
        let value = value.map(|v| scrypto_encode(&v).unwrap());
        rows.put(
            Table::MetadataEntry,
            [
                entity.as_bytes(),
                &key(name)[..],
                &u64::to_be_bytes(version)[..],
            ]
            .concat(),
            kv_entry_value(value.as_deref(), locked),
        );
    }
    for (version, count) in [(10u64, 2u64), (12, 3), (15, 2), (30, 3)] {
        rows.put(
            Table::MetadataCount,
            [entity.as_bytes(), &version.to_be_bytes()[..]].concat(),
            count.to_be_bytes().to_vec(),
        );
    }
    store.commit(&rows).unwrap();
    (store, entity)
}

type Page = (u64, Vec<(String, u64)>, Option<String>);

fn page(store: &Store, entity: &NodeId, at: u64, cursor: Option<&str>, limit: usize) -> Page {
    let (total, items, next) =
        metadata_page(&store.view(), &enc(), entity, at, (cursor, limit)).unwrap();
    let items = items
        .into_iter()
        .map(|i| (i.key, i.last_updated_at_state_version))
        .collect();
    (total, items, next)
}

fn named(items: &[(&str, u64)]) -> Vec<(String, u64)> {
    items.iter().map(|(k, v)| ((*k).to_string(), *v)).collect()
}

#[test]
fn keys_come_newest_first_without_emptied_ones_with_the_count_then() {
    let dir = tempfile::tempdir().unwrap();
    let (store, entity) = store(dir.path());
    assert_eq!(
        page(&store, &entity, 20, None, 100),
        (2, named(&[("tags", 12), ("name", 20)]), None)
    );
    // Before icon_url was emptied it is listed, after name in its transaction.
    assert_eq!(
        page(&store, &entity, 12, None, 100),
        (
            3,
            named(&[("tags", 12), ("icon_url", 10), ("name", 10)]),
            None
        )
    );
    assert_eq!(page(&store, &entity, 7, None, 100), (0, vec![], None));
}

#[test]
fn an_item_holds_the_value_its_lock_and_its_last_write() {
    let dir = tempfile::tempdir().unwrap();
    let (store, entity) = store(dir.path());
    let (_, items, _) = metadata_page(&store.view(), &enc(), &entity, 40, (None, 100)).unwrap();
    let tags = items.iter().find(|i| i.key == "tags").unwrap();
    assert!(tags.is_locked);
    assert_eq!(
        serde_json::to_value(tags).unwrap(),
        json!({
            "key": "tags",
            "value": {
                "raw_hex": hex::encode(
                    scrypto_encode(&MetadataValue::StringArray(vec!["t".into()])).unwrap()
                ),
                "programmatic_json": {
                    "kind": "Enum",
                    "variant_id": "128",
                    "fields": [{"kind": "Array", "element_kind": "String",
                                "elements": [{"kind": "String", "value": "t"}]}]
                },
                "typed": {"type": "StringArray", "values": ["t"]}
            },
            "is_locked": true,
            "last_updated_at_state_version": 12
        })
    );
}

#[test]
fn a_cursor_carries_on_where_the_page_ended() {
    let dir = tempfile::tempdir().unwrap();
    let (store, entity) = store(dir.path());
    let (total, items, next) = page(&store, &entity, 40, None, 2);
    assert_eq!((total, items), (3, named(&[("info", 30), ("tags", 12)])));
    let (_, items, next) = page(&store, &entity, 40, next.as_deref(), 2);
    assert_eq!((items, next), (named(&[("name", 20)]), None));
    // A cursor that is not this entity's, or not a cursor: the first page.
    for bad in ["zz", "", "00"] {
        assert_eq!(
            page(&store, &entity, 40, Some(bad), 2),
            page(&store, &entity, 40, None, 2)
        );
    }
}

#[test]
fn the_read_limit_ends_a_page_with_a_cursor_past_the_last_key_read() {
    let dir = tempfile::tempdir().unwrap();
    let (store, entity) = store(dir.path());
    let read = |cursor: Option<&str>, limit| {
        let (_, items, next) =
            metadata_page_reading(&store.view(), &enc(), &entity, 20, (cursor, 100), limit)
                .unwrap();
        let items: Vec<String> = items.into_iter().map(|i| i.key).collect();
        (items, next)
    };
    let (items, next) = read(None, 2);
    assert_eq!(items, vec!["tags"]);
    let (items, next) = read(next.as_deref(), 2);
    assert_eq!(items, vec!["name"]);
    assert_eq!(read(next.as_deref(), 2), (vec![], None));
}

#[test]
fn an_entity_is_found_once_created_and_pre_allocated_ones_always() {
    let dir = tempfile::tempdir().unwrap();
    let (store, entity) = store(dir.path());
    assert_eq!(lookup(&store.view(), &entity, 5).unwrap(), Lookup::Exists);
    assert_eq!(lookup(&store.view(), &entity, 4).unwrap(), Lookup::NotFound);
    let unknown = node(EntityType::GlobalFungibleResourceManager, 8);
    assert_eq!(
        lookup(&store.view(), &unknown, 40).unwrap(),
        Lookup::NotFound
    );
    for kind in [
        EntityType::GlobalPreallocatedSecp256k1Account,
        EntityType::GlobalPreallocatedEd25519Account,
        EntityType::GlobalPreallocatedSecp256k1Identity,
        EntityType::GlobalPreallocatedEd25519Identity,
    ] {
        assert_eq!(
            lookup(&store.view(), &node(kind, 9), 40).unwrap(),
            Lookup::PreAllocated
        );
    }
    // Internal entities: known by their parent.
    let vault = node(EntityType::InternalFungibleVault, 6);
    assert_eq!(lookup(&store.view(), &vault, 40).unwrap(), Lookup::NotFound);
}

#[test]
fn a_pre_allocated_account_has_its_owner_keys_and_badge() {
    let account = node(EntityType::GlobalPreallocatedEd25519Account, 7);
    let (total, items, next) = pre_allocated_page(&account, &enc()).unwrap();
    assert_eq!((total, next), (2, None));
    let json = serde_json::to_value(&items).unwrap();
    assert_eq!(json[0]["key"], "owner_keys");
    assert_eq!(json[0]["is_locked"], false);
    assert_eq!(
        json[0]["value"]["typed"],
        json!({"type": "PublicKeyHashArray", "values": [
            {"key_hash_type": "EddsaEd25519", "hash_hex": hex::encode([7u8; 29])}
        ]})
    );
    assert_eq!(json[1]["key"], "owner_badge");
    assert_eq!(json[1]["is_locked"], true);
    assert_eq!(
        json[1]["value"]["typed"],
        json!({"type": "NonFungibleLocalId", "value": format!("[{}]", hex::encode(account.as_bytes()))})
    );
    assert_eq!(json[1]["last_updated_at_state_version"], 0);
    assert!(pre_allocated_page(&node(EntityType::GlobalAccount, 7), &enc()).is_none());
}
