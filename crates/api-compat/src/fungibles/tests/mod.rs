#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    reason = "tests"
)]

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::math::Decimal;
use radix_common::network::NetworkDefinition;
use radix_common::types::{EntityType, NodeId};

use crate::support_tests::{gunzip_lines, walk};

use super::{
    FungiblesError, FungiblesRequest, PAGE_SIZE, VaultRow, page_from_rows, vaults_page_from_rows,
};
use crate::model::{FungibleItem, FungiblesPage, LedgerState};

mod amounts;
mod pages;
mod recorded;

fn node(kind: EntityType, n: u32) -> NodeId {
    let mut bytes = [0u8; NodeId::LENGTH];
    bytes[0] = kind as u8;
    bytes[1..5].copy_from_slice(&n.to_be_bytes());
    NodeId(bytes)
}

fn state() -> LedgerState {
    LedgerState {
        network: "stokenet".into(),
        state_version: 100,
        proposer_round_timestamp: "2026-12-08T23:00:00.000Z".into(),
        epoch: 7,
        round: 3,
    }
}

fn enc() -> AddressBech32Encoder {
    AddressBech32Encoder::new(&NetworkDefinition::stokenet())
}

fn owner() -> NodeId {
    node(EntityType::GlobalAccount, 1)
}

fn row(resource: u32, vault: u32, created: (u64, u32), amount: &str, updated: u64) -> VaultRow {
    VaultRow {
        resource: node(EntityType::GlobalFungibleResourceManager, resource),
        vault: node(EntityType::InternalFungibleVault, vault),
        created,
        amount: Decimal::try_from(amount).unwrap(),
        last_updated: updated,
    }
}

fn page(rows: Vec<VaultRow>, per_vault: bool, cursor: Option<&str>) -> FungiblesPage {
    page_from_rows(
        rows,
        &enc(),
        state(),
        &FungiblesRequest {
            owner: owner(),
            address: "the address as asked",
            per_vault,
            cursor,
        },
    )
    .unwrap()
}

fn resource_order(p: &FungiblesPage) -> Vec<String> {
    p.items
        .iter()
        .map(|i| match i {
            FungibleItem::Global {
                resource_address, ..
            }
            | FungibleItem::Vault {
                resource_address, ..
            } => resource_address.clone(),
        })
        .collect()
}

fn addr(n: u32) -> String {
    enc()
        .encode(node(EntityType::GlobalFungibleResourceManager, n).as_bytes())
        .unwrap()
}

fn rebuild_and_compare(network: &NetworkDefinition, record: &serde_json::Value) -> bool {
    let response = &record["response"];
    if response.get("ledger_state").is_none()
        || response.get("next_cursor").is_some()
        || record["request"].get("cursor").is_some()
    {
        return false;
    }
    let dec = AddressBech32Decoder::new(network);
    let node_of = |a: &serde_json::Value| -> NodeId {
        let (_, bytes) = dec.validate_and_decode(a.as_str().unwrap()).unwrap();
        NodeId(bytes.try_into().unwrap())
    };
    let per_vault = record["request"]["aggregation_level"] == "Vault";
    // Creation keys that count down in the recorded order reproduce it.
    let mut key = u64::MAX / 2;
    let mut rows = Vec::new();
    for item in response["items"].as_array().unwrap() {
        let resource = node_of(&item["resource_address"]);
        if per_vault {
            if item["vaults"].get("next_cursor").is_some() {
                return false;
            }
            for v in item["vaults"]["items"].as_array().unwrap() {
                key -= 1;
                rows.push(VaultRow {
                    resource,
                    vault: node_of(&v["vault_address"]),
                    created: (key, 0),
                    amount: Decimal::try_from(v["amount"].as_str().unwrap()).unwrap(),
                    last_updated: v["last_updated_at_state_version"].as_u64().unwrap(),
                });
            }
        } else {
            key -= 1;
            rows.push(VaultRow {
                resource,
                vault: resource,
                created: (key, 0),
                amount: Decimal::try_from(item["amount"].as_str().unwrap()).unwrap(),
                last_updated: item["last_updated_at_state_version"].as_u64().unwrap(),
            });
        }
    }
    let ls = &response["ledger_state"];
    let ledger_state = LedgerState {
        network: ls["network"].as_str().unwrap().into(),
        state_version: ls["state_version"].as_u64().unwrap(),
        proposer_round_timestamp: ls["proposer_round_timestamp"].as_str().unwrap().into(),
        epoch: ls["epoch"].as_u64().unwrap(),
        round: ls["round"].as_u64().unwrap(),
    };
    let address = response["address"].as_str().unwrap();
    let ours = page_from_rows(
        rows,
        &AddressBech32Encoder::new(network),
        ledger_state,
        &FungiblesRequest {
            owner: node_of(&response["address"]),
            address,
            per_vault,
            cursor: None,
        },
    )
    .unwrap();
    assert_eq!(&serde_json::to_value(&ours).unwrap(), response, "{address}");
    true
}

fn global_amount(rows: Vec<VaultRow>) -> Result<String, FungiblesError> {
    let p = page_from_rows(
        rows,
        &enc(),
        state(),
        &FungiblesRequest {
            owner: owner(),
            address: "the address as asked",
            per_vault: false,
            cursor: None,
        },
    )?;
    match &p.items[0] {
        FungibleItem::Global { amount, .. } => Ok(amount.clone()),
        FungibleItem::Vault { .. } => panic!("a global item was asked"),
    }
}
