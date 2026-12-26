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
    NonFungiblesRequest, fill_ids, held_ids, id_cursor_key, id_shares, id_shares_of_many, ids_page,
    listed_vaults, non_fungible_vaults_page, non_fungibles_page,
};
use crate::fungibles::VaultRow;
use crate::kv::read_share;
use crate::model::{LedgerState, NonFungibleItem};
use crate::support_tests::each_recorded;

mod ids;
mod pages;
mod recorded;
mod shares;

use radixd_ledger_types::test_support::test_node_be as node;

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
    let mut ours = non_fungibles_page(
        rows,
        &AddressBech32Encoder::new(network),
        serde_json::from_value::<LedgerStateIn>(response["ledger_state"].clone())
            .unwrap()
            .into(),
        &NonFungiblesRequest {
            address: request["address"].as_str().unwrap(),
            per_vault: request["aggregation_level"] == "Vault",
            cursor: None,
        },
    )
    .unwrap();
    if request["opt_ins"]["non_fungible_include_nfids"] == true {
        fill_ids(&store.view(), listed_vaults(&mut ours), 50_000).unwrap();
    }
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
    let mut ours = non_fungible_vaults_page(
        rows,
        &AddressBech32Encoder::new(network),
        ledger_state_of(response),
        (&node_of(network, &response["address"]), &resource),
        None,
    )
    .unwrap();
    if request["opt_ins"]["non_fungible_include_nfids"] == true {
        fill_ids(&store.view(), ours.items.iter_mut(), 50_000).unwrap();
    }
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
        &store.view(),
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
