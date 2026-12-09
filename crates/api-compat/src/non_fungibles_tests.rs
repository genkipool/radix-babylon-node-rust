#![allow(
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::panic,
    reason = "tests"
)]

use std::str::FromStr;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::data::scrypto::scrypto_encode;
use radix_common::math::Decimal;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::NonFungibleLocalId;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{Batch, Store, Table, nf_order_key, nf_order_value};

use super::{
    NonFungiblesRequest, held_ids, id_cursor_key, ids_page, non_fungibles_page,
    resource_vaults_page,
};
use crate::fungibles::VaultRow;
use crate::model::{LedgerState, NonFungibleItem};
use crate::test_support::{gunzip_lines, walk};

fn node(kind: EntityType, n: u32) -> NodeId {
    let mut bytes = [0u8; NodeId::LENGTH];
    bytes[0] = kind as u8;
    bytes[1..5].copy_from_slice(&n.to_be_bytes());
    NodeId(bytes)
}

fn state() -> LedgerState {
    LedgerState {
        network: "stokenet".into(),
        state_version: 1000,
        proposer_round_timestamp: "2026-12-09T00:00:00Z".into(),
        epoch: 1,
        round: 1,
    }
}

fn enc() -> AddressBech32Encoder {
    AddressBech32Encoder::new(&NetworkDefinition::stokenet())
}

/// Writes ids into a vault: `(first seen, place, held, id)`.
fn put_ids(store: &Store, vault: &NodeId, ids: &[(u64, u32, bool, NonFungibleLocalId)]) {
    let mut b = Batch::new(1, 1);
    for (first, place, held, id) in ids {
        b.put(
            Table::NfOrder,
            nf_order_key(vault.as_bytes(), *first, *place),
            nf_order_value(*held, &scrypto_encode(id).unwrap()),
        );
    }
    store.seed(b.puts()).unwrap();
}

#[test]
fn held_ids_page_newest_first_past_left_ones_and_the_cursor_walks_them_all_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let vault = node(EntityType::InternalNonFungibleVault, 1);
    // 700 entries over 350 versions, two per version (places 0 and 255 to cross a byte);
    // every third one has left the vault.
    let mut entries = Vec::new();
    for i in 0..700u32 {
        let first = 10 + u64::from(i / 2);
        let place = if i % 2 == 0 { 0 } else { 255 };
        entries.push((
            first,
            place,
            i % 3 != 0,
            NonFungibleLocalId::integer(u64::from(i)),
        ));
    }
    put_ids(&store, &vault, &entries);
    // Another vault's ids are not read.
    put_ids(
        &store,
        &node(EntityType::InternalNonFungibleVault, 2),
        &[(5, 0, true, NonFungibleLocalId::integer(9999))],
    );
    let mut expected: Vec<String> = entries
        .iter()
        .filter(|e| e.2)
        .map(|e| e.3.to_string())
        .collect();
    expected.reverse();

    let mut seen = Vec::new();
    let mut from = None;
    let mut pages = 0;
    loop {
        let (ids, next) = held_ids(&store, &vault, from, 100).unwrap();
        pages += 1;
        assert!(ids.len() <= 100);
        seen.extend(ids);
        match next {
            Some(cursor) => from = Some(id_cursor_key(&vault, &cursor).unwrap()),
            None => break,
        }
    }
    assert_eq!(seen, expected);
    assert_eq!(pages, expected.len().div_ceil(100));
}

#[test]
fn global_items_count_ids_and_vault_items_carry_them_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 1);
    let (v1, v2) = (
        node(EntityType::InternalNonFungibleVault, 1),
        node(EntityType::InternalNonFungibleVault, 2),
    );
    let id = NonFungibleLocalId::integer;
    put_ids(&store, &v1, &[(5, 0, true, id(1)), (6, 0, true, id(6))]);
    let rows = vec![
        VaultRow {
            resource,
            vault: v1,
            created: (5, 0),
            amount: Decimal::from(2),
            last_updated: 6,
        },
        VaultRow {
            resource,
            vault: v2,
            created: (7, 0),
            amount: Decimal::ZERO,
            last_updated: 8,
        },
    ];
    let request = |per_vault, include_ids| NonFungiblesRequest {
        address: "account",
        per_vault,
        include_ids,
        cursor: None,
    };
    let global =
        non_fungibles_page(&store, rows.clone(), &enc(), state(), &request(false, true)).unwrap();
    let NonFungibleItem::Global {
        amount,
        last_updated_at_state_version,
        ..
    } = &global.items[0]
    else {
        panic!("global");
    };
    assert_eq!((*amount, *last_updated_at_state_version), (2, 8));
    let per_vault = serde_json::to_value(
        non_fungibles_page(&store, rows.clone(), &enc(), state(), &request(true, true)).unwrap(),
    )
    .unwrap();
    let vaults = &per_vault["items"][0]["vaults"]["items"];
    // Newest vault first; ids newest first; an empty vault is listed with no ids.
    assert_eq!(vaults[0]["total_count"], 0);
    assert_eq!(vaults[0]["items"], serde_json::json!([]));
    assert_eq!(vaults[1]["total_count"], 2);
    assert_eq!(vaults[1]["items"], serde_json::json!(["#6#", "#1#"]));
    // Without the opt-in, no ids.
    let bare = serde_json::to_value(
        non_fungibles_page(&store, rows, &enc(), state(), &request(true, false)).unwrap(),
    )
    .unwrap();
    assert!(
        bare["items"][0]["vaults"]["items"][0]
            .get("items")
            .is_none()
    );
}

/// The recorded non-fungibles answers that fit a page, rebuilt from their own vaults and ids.
#[test]
fn recorded_answers_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let mut checked = 0;
    for file in walk(std::path::Path::new(&root)) {
        let name = file.to_string_lossy().into_owned();
        if !name.ends_with("state__entity__page__non-fungibles.jsonl.gz") {
            continue;
        }
        let network = if name.contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        for line in gunzip_lines(&file) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            if rebuild_and_compare(&network, &record) {
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no recorded page checked");
    println!("recorded non-fungibles answers equal: {checked}");
}

fn rebuild_and_compare(network: &NetworkDefinition, record: &serde_json::Value) -> bool {
    let response = &record["response"];
    let request = &record["request"];
    let Some(items) = response["items"].as_array() else {
        return false;
    };
    let paged = |v: &serde_json::Value| v.get("next_cursor").is_some();
    if paged(response)
        || items.iter().any(|i| {
            paged(&i["vaults"]) || i["vaults"]["items"].as_array().unwrap().iter().any(paged)
        })
    {
        return false;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let dec = AddressBech32Decoder::new(network);
    let node_of = |a: &serde_json::Value| -> NodeId {
        let (_, bytes) = dec.validate_and_decode(a.as_str().unwrap()).unwrap();
        NodeId(bytes.try_into().unwrap())
    };
    // Newest first in the answer: give each resource's vaults, and each vault's ids,
    // falling versions.
    let mut rows = Vec::new();
    let mut version = u64::MAX / 2;
    for item in items {
        let resource = node_of(&item["resource_address"]);
        for v in item["vaults"]["items"].as_array().unwrap() {
            version -= 1;
            let vault = node_of(&v["vault_address"]);
            rows.push(VaultRow {
                resource,
                vault,
                created: (version, 0),
                amount: Decimal::from(v["total_count"].as_u64().unwrap()),
                last_updated: v["last_updated_at_state_version"].as_u64().unwrap(),
            });
            let ids: Vec<_> = v["items"]
                .as_array()
                .unwrap()
                .iter()
                .rev()
                .enumerate()
                .map(|(i, id)| {
                    (
                        1,
                        u32::try_from(i).unwrap(),
                        true,
                        NonFungibleLocalId::from_str(id.as_str().unwrap()).unwrap(),
                    )
                })
                .collect();
            put_ids(&store, &vault, &ids);
        }
    }
    let ours = non_fungibles_page(
        &store,
        rows,
        &AddressBech32Encoder::new(network),
        serde_json::from_value::<LedgerStateIn>(response["ledger_state"].clone())
            .unwrap()
            .into(),
        &NonFungiblesRequest {
            address: request["address"].as_str().unwrap(),
            per_vault: request["aggregation_level"] == "Vault",
            include_ids: request["opt_ins"]["non_fungible_include_nfids"] == true,
            cursor: None,
        },
    )
    .unwrap();
    assert_eq!(&serde_json::to_value(&ours).unwrap(), response);
    true
}

#[derive(serde::Deserialize)]
struct LedgerStateIn {
    network: String,
    state_version: u64,
    proposer_round_timestamp: String,
    epoch: u64,
    round: u64,
}

impl From<LedgerStateIn> for LedgerState {
    fn from(s: LedgerStateIn) -> Self {
        Self {
            network: s.network,
            state_version: s.state_version,
            proposer_round_timestamp: s.proposer_round_timestamp,
            epoch: s.epoch,
            round: s.round,
        }
    }
}

fn ledger_state_of(response: &serde_json::Value) -> LedgerState {
    serde_json::from_value::<LedgerStateIn>(response["ledger_state"].clone())
        .unwrap()
        .into()
}

/// The recorded `non-fungible-vaults` and `non-fungible-vault/ids` answers that fit a page,
/// rebuilt from their own vaults and ids.
#[test]
fn recorded_vault_and_id_answers_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let (mut vaults, mut ids) = (0, 0);
    for file in walk(std::path::Path::new(&root)) {
        let name = file.to_string_lossy().into_owned();
        let is_vaults = name.ends_with("state__entity__page__non-fungible-vaults.jsonl.gz");
        let is_ids = name.ends_with("state__entity__page__non-fungible-vault__ids.jsonl.gz");
        if !is_vaults && !is_ids {
            continue;
        }
        let network = if name.contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        for line in gunzip_lines(&file) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            if is_vaults && rebuild_vaults(&network, &record) {
                vaults += 1;
            }
            if is_ids && rebuild_ids(&network, &record) {
                ids += 1;
            }
        }
    }
    assert!(vaults > 0 && ids > 0, "no recorded page checked");
    println!("recorded non-fungible-vaults answers equal: {vaults}; vault ids: {ids}");
}

fn node_of(network: &NetworkDefinition, a: &serde_json::Value) -> NodeId {
    let (_, bytes) = AddressBech32Decoder::new(network)
        .validate_and_decode(a.as_str().unwrap())
        .unwrap();
    NodeId(bytes.try_into().unwrap())
}

/// Ids newest first in an answer, stored so they come out in that order.
fn put_answer_ids(store: &Store, vault: &NodeId, ids: &serde_json::Value) {
    let ids: Vec<_> = ids
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .enumerate()
        .map(|(i, id)| {
            (
                1,
                u32::try_from(i).unwrap(),
                true,
                NonFungibleLocalId::from_str(id.as_str().unwrap()).unwrap(),
            )
        })
        .collect();
    put_ids(store, vault, &ids);
}

fn rebuild_vaults(network: &NetworkDefinition, record: &serde_json::Value) -> bool {
    let (request, response) = (&record["request"], &record["response"]);
    let items = response["items"].as_array().unwrap();
    if response.get("next_cursor").is_some() || items.iter().any(|v| v.get("next_cursor").is_some())
    {
        return false;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let resource = node_of(network, &response["resource_address"]);
    let mut version = u64::MAX / 2;
    let mut rows = Vec::new();
    for v in items {
        version -= 1;
        let vault = node_of(network, &v["vault_address"]);
        rows.push(VaultRow {
            resource,
            vault,
            created: (version, 0),
            amount: Decimal::from(v["total_count"].as_u64().unwrap()),
            last_updated: v["last_updated_at_state_version"].as_u64().unwrap(),
        });
        if let Some(ids) = v.get("items") {
            put_answer_ids(&store, &vault, ids);
        }
    }
    let ours = resource_vaults_page(
        &store,
        rows,
        &AddressBech32Encoder::new(network),
        ledger_state_of(response),
        (&node_of(network, &response["address"]), &resource),
        (
            None,
            request["opt_ins"]["non_fungible_include_nfids"] == true,
        ),
    )
    .unwrap();
    assert_eq!(&serde_json::to_value(&ours).unwrap(), response);
    true
}

fn rebuild_ids(network: &NetworkDefinition, record: &serde_json::Value) -> bool {
    let (request, response) = (&record["request"], &record["response"]);
    if response.get("next_cursor").is_some() {
        return false;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let resource = node_of(network, &response["resource_address"]);
    let vault = node_of(network, &request["vault_address"]);
    let total = response["total_count"].as_u64().unwrap();
    let rows = if total == 0 {
        Vec::new()
    } else {
        put_answer_ids(&store, &vault, &response["items"]);
        vec![VaultRow {
            resource,
            vault,
            created: (1, 0),
            amount: Decimal::from(total),
            last_updated: 1,
        }]
    };
    let ours = ids_page(
        &store,
        &rows,
        &AddressBech32Encoder::new(network),
        ledger_state_of(response),
        (&node_of(network, &response["address"]), &resource, &vault),
        (None, crate::fungibles::PAGE_SIZE),
    )
    .unwrap();
    assert_eq!(&serde_json::to_value(&ours).unwrap(), response);
    true
}

/// A vault's ids walked a page of 2 at a time come out once each, newest first, and a
/// vault the entity does not hold reads empty.
#[test]
fn the_ids_page_walks_with_its_cursor_and_knows_only_the_entitys_vaults() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let (owner, resource) = (
        node(EntityType::GlobalAccount, 1),
        node(EntityType::GlobalNonFungibleResourceManager, 2),
    );
    let vault = node(EntityType::InternalNonFungibleVault, 3);
    let ids: Vec<_> = (1..=5u64)
        .map(|n| (n * 10, 0, n != 3, NonFungibleLocalId::integer(n)))
        .collect();
    put_ids(&store, &vault, &ids);
    let rows = vec![VaultRow {
        resource,
        vault,
        created: (1, 0),
        amount: Decimal::from(4),
        last_updated: 50,
    }];
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = ids_page(
            &store,
            &rows,
            &enc(),
            state(),
            (&owner, &resource, &vault),
            (cursor.as_deref(), 2),
        )
        .unwrap();
        assert_eq!(page.total_count, 4);
        assert!(page.items.len() <= 2);
        seen.extend(page.items);
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, ["#5#", "#4#", "#2#", "#1#"]);
    let other = node(EntityType::InternalNonFungibleVault, 4);
    let page = ids_page(
        &store,
        &rows,
        &enc(),
        state(),
        (&owner, &resource, &other),
        (None, 100),
    )
    .unwrap();
    assert_eq!((page.total_count, page.items.len()), (0, 0));
    // A cursor that is not one of this route's: the first page.
    let ids = |cursor| {
        ids_page(
            &store,
            &rows,
            &enc(),
            state(),
            (&owner, &resource, &vault),
            (cursor, 2),
        )
        .map(|page| page.items)
    };
    assert_eq!(ids(Some("zz")).unwrap(), ids(None).unwrap());
}
