#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radixd_index_store::{
    Batch, PLACE_UNKNOWN, Store, Table, blueprint_type_key, first_seen_value, map_entry_key,
    nf_data_value,
};
use serde_json::json;

use super::{DataError, data_schema, id_type, id_type_name, read_data};

#[derive(ScryptoSbor)]
pub(crate) struct Badge {
    pub(crate) level: u8,
}

use radixd_ledger_types::test_support::test_node as node;

fn id(n: u64) -> Vec<u8> {
    scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()
}

fn badge(level: u8) -> Vec<u8> {
    scrypto_encode(&Badge { level }).unwrap()
}

const HASH: SchemaHash = SchemaHash(Hash([7; 32]));

/// `nft` has integer ids whose data is a [`Badge`], a type of its own.
pub(crate) fn put_badge_type(rows: &mut Batch, nft: &NodeId) {
    let (type_id, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    rows.put(
        Table::NfIdType,
        nft.as_bytes().to_vec(),
        scrypto_encode(&NonFungibleIdType::Integer).unwrap(),
    );
    rows.put(
        Table::NfDataType,
        nft.as_bytes().to_vec(),
        scrypto_encode(&GenericSubstitution::Local(ScopedTypeId(HASH, type_id))).unwrap(),
    );
    rows.put(
        Table::Schema,
        [nft.as_bytes(), &HASH.0.0[..]].concat(),
        scrypto_encode(&schema).unwrap(),
    );
}

/// A resource whose `Badge` data type is its own: #1 minted at 10 (updated at 25), #2 minted at
/// 10 after #1 (burned at 22), #3 at 20, #4 first seen at 30 (mint unverified), #5 minted at 5
/// with its data known only from 30.
fn store(dir: &std::path::Path) -> (Store, NodeId) {
    let store = Store::open(dir, false).unwrap();
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let mut rows = Batch::new(1, 40);
    put_badge_type(&mut rows, &nft);
    let key = |n| [nft.as_bytes(), &id(n)[..]].concat();
    for (n, version, place) in [
        (1, 10, 0),
        (2, 10, 1),
        (3, 20, 0),
        (4, 30, PLACE_UNKNOWN),
        (5, 5, 0),
    ] {
        rows.put(Table::NfMint, key(n), first_seen_value(version, place));
    }
    for (n, version, level) in [
        (1, 10, Some(1)),
        (1, 25, Some(2)),
        (2, 10, Some(3)),
        (2, 22, None),
        (3, 20, Some(4)),
        (4, 30, Some(5)),
        (5, 30, Some(6)),
    ] {
        rows.put(
            Table::NfData,
            map_entry_key(nft.as_bytes(), &id(n), version),
            nf_data_value(level.map(badge).as_deref()),
        );
    }
    store.commit(&rows).unwrap();
    (store, nft)
}

fn enc() -> AddressBech32Encoder {
    AddressBech32Encoder::new(&NetworkDefinition::stokenet())
}

fn ids(texts: &[&str]) -> Vec<String> {
    texts.iter().map(ToString::to_string).collect()
}

/// (id, burned, level, last updated) of each item.
fn summary(items: &[crate::model::NonFungibleDataItem]) -> Vec<(String, bool, Option<u64>, u64)> {
    items
        .iter()
        .map(|i| {
            let level = i.data.as_ref().map(|d| {
                assert_eq!(d.raw_hex[..2], *"5c");
                d.programmatic_json["fields"][0]["value"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap()
            });
            (
                i.non_fungible_id.clone(),
                i.is_burned,
                level,
                i.last_updated_at_state_version,
            )
        })
        .collect()
}

#[test]
fn ids_are_answered_latest_mint_first_with_their_data_as_it_stood() {
    let dir = tempfile::tempdir().unwrap();
    let (store, nft) = store(dir.path());
    // Asked twice, in another spelling, or never minted: answered once, or not at all.
    let asked = ids(&["#1#", "#2#", "#3#", "#4#", "#1#", "#01#", "#9#"]);
    let items = read_data(&store.view(), &enc(), &nft, &asked, 40).unwrap();
    assert_eq!(
        summary(&items),
        [
            ("#4#".into(), false, Some(5), 30),
            ("#3#".into(), false, Some(4), 20),
            ("#2#".into(), true, None, 22),
            ("#1#".into(), false, Some(2), 25),
        ]
    );
    let first = &items[0].data.as_ref().unwrap();
    assert_eq!(first.raw_hex, hex::encode(badge(5)));
    assert_eq!(
        first.programmatic_json,
        json!({"kind": "Tuple", "type_name": "Badge", "fields": [
            {"kind": "U8", "field_name": "level", "value": "5"}]})
    );
    // Earlier: #2 not burned yet, #1 not updated yet, #3 minted at the version itself.
    let items = read_data(
        &store.view(),
        &enc(),
        &nft,
        &ids(&["#1#", "#2#", "#3#"]),
        20,
    )
    .unwrap();
    assert_eq!(
        summary(&items),
        [
            ("#3#".into(), false, Some(4), 20),
            ("#2#".into(), false, Some(3), 10),
            ("#1#".into(), false, Some(1), 10),
        ]
    );
    // Before #1's mint: left out.
    assert_eq!(
        read_data(&store.view(), &enc(), &nft, &ids(&["#1#", "#3#"]), 9)
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn an_id_whose_state_then_is_only_known_from_later_is_not_answered() {
    let dir = tempfile::tempdir().unwrap();
    let (store, nft) = store(dir.path());
    // #4's mint is unverified (it may be before 29); #5's data is only known from 30.
    for (asked, at) in [("#4#", 29), ("#5#", 29)] {
        assert!(matches!(
            read_data(&store.view(), &enc(), &nft, &ids(&[asked]), at),
            Err(DataError::Unknowable)
        ));
    }
    assert_eq!(
        read_data(&store.view(), &enc(), &nft, &ids(&["#5#"]), 30)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_resource_s_id_type_and_its_schema_local_or_remote() {
    let dir = tempfile::tempdir().unwrap();
    let (store, nft) = store(dir.path());
    assert_eq!(
        id_type(&store.view(), &nft).unwrap(),
        NonFungibleIdType::Integer
    );
    assert_eq!(
        [
            NonFungibleIdType::String,
            NonFungibleIdType::Integer,
            NonFungibleIdType::Bytes,
            NonFungibleIdType::RUID
        ]
        .map(id_type_name),
        ["String", "Integer", "Bytes", "Ruid"]
    );
    let (type_id, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    assert_eq!(
        data_schema(&store.view(), &nft).unwrap(),
        (schema.clone(), type_id)
    );

    // A type named by a package blueprint, its schema stored by the package.
    let other = node(EntityType::GlobalNonFungibleResourceManager, 6);
    let package = PackageAddress::new_or_panic(node(EntityType::GlobalPackage, 7).0);
    let remote = GenericSubstitution::Remote(BlueprintTypeIdentifier {
        package_address: package,
        blueprint_name: "Shop".into(),
        type_name: "Badge".into(),
    });
    let mut rows = Batch::new(41, 41);
    rows.put(
        Table::NfDataType,
        other.as_bytes().to_vec(),
        scrypto_encode(&remote).unwrap(),
    );
    rows.put(
        Table::BlueprintType,
        blueprint_type_key(package.as_node_id().as_bytes(), "Shop", "Badge"),
        [&HASH.0.0[..], &scrypto_encode(&type_id).unwrap()].concat(),
    );
    store.commit(&rows).unwrap();
    // The package's schema is not there yet.
    assert!(matches!(
        data_schema(&store.view(), &other),
        Err(DataError::Malformed)
    ));
    let mut rows = Batch::new(42, 42);
    rows.put(
        Table::Schema,
        [package.as_node_id().as_bytes(), &HASH.0.0[..]].concat(),
        scrypto_encode(&schema).unwrap(),
    );
    store.commit(&rows).unwrap();
    assert_eq!(
        data_schema(&store.view(), &other).unwrap(),
        (schema, type_id)
    );
    // A resource the index knows nothing of.
    let unknown = node(EntityType::GlobalNonFungibleResourceManager, 8);
    assert!(id_type(&store.view(), &unknown).is_err());
    assert!(data_schema(&store.view(), &unknown).is_err());
}

#[test]
fn ids_minted_together_with_unknown_places_come_by_their_hash_greatest_first() {
    let dir = tempfile::tempdir().unwrap();
    let (store, nft) = store(dir.path());
    // #6 first seen at 30 too (mint unverified), next to #4.
    let mut rows = Batch::new(41, 41);
    rows.put(
        Table::NfMint,
        [nft.as_bytes(), &id(6)[..]].concat(),
        first_seen_value(30, PLACE_UNKNOWN),
    );
    rows.put(
        Table::NfData,
        map_entry_key(nft.as_bytes(), &id(6), 30),
        nf_data_value(Some(&badge(7))),
    );
    store.commit(&rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let by_hash = |n| radixd_ingest::storage_order_place(PLACE_UNKNOWN, PLACE_UNKNOWN, &id(n));
    let mut expected = [4u64, 6];
    expected.sort_by_key(|n| std::cmp::Reverse(by_hash(*n)));
    for asked in [["#4#", "#6#"], ["#6#", "#4#"]] {
        let asked: Vec<String> = asked.iter().map(|s| (*s).to_owned()).collect();
        let got: Vec<String> = read_data(&store.view(), &enc, &nft, &asked, 40)
            .unwrap()
            .into_iter()
            .map(|i| i.non_fungible_id)
            .collect();
        let want: Vec<String> = expected.iter().map(|n| format!("#{n}#")).collect();
        assert_eq!(got, want);
    }
}
