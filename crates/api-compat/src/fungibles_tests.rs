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

use crate::test_support::{gunzip_lines, walk};

use super::{
    FungiblesError, FungiblesRequest, PAGE_SIZE, VaultRow, page_from_rows, vaults_page_from_rows,
};
use crate::model::{FungibleItem, FungiblesPage, LedgerState};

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

#[test]
fn resources_come_newest_first_and_ties_go_by_place_in_the_receipt() {
    let p = page(
        vec![
            row(1, 10, (5, 0), "1", 5),
            row(2, 20, (9, 0), "2", 9),
            // Created in the same transaction as resource 2's vault, but after it.
            row(3, 30, (9, 1), "3", 9),
        ],
        false,
        None,
    );
    assert_eq!(resource_order(&p), vec![addr(3), addr(2), addr(1)]);
    assert_eq!(p.total_count, 3);
    assert_eq!(p.next_cursor, None);
}

#[test]
fn a_resource_is_first_seen_with_its_first_vault_and_its_vaults_go_newest_first() {
    let p = page(
        vec![
            row(1, 10, (2, 0), "1", 40),
            row(1, 11, (8, 0), "0", 8),
            row(2, 20, (5, 0), "7", 5),
        ],
        true,
        None,
    );
    // Resource 1 was first seen at 2, before resource 2 (5), so it comes last.
    assert_eq!(resource_order(&p), vec![addr(2), addr(1)]);
    let FungibleItem::Vault { vaults, .. } = &p.items[1] else {
        panic!("per vault");
    };
    let amounts: Vec<_> = vaults.items.iter().map(|v| v.amount.as_str()).collect();
    // The empty vault is listed, and it is the newer one.
    assert_eq!(amounts, vec!["0", "1"]);
    assert_eq!(vaults.total_count, 2);
}

#[test]
fn global_items_sum_the_vaults_and_take_the_newest_update() {
    let p = page(
        vec![
            row(1, 10, (2, 0), "1.5", 40),
            row(1, 11, (8, 0), "2.25", 30),
        ],
        false,
        None,
    );
    assert_eq!(
        p.items,
        vec![FungibleItem::Global {
            resource_address: addr(1),
            amount: "3.75".into(),
            last_updated_at_state_version: 40,
        }]
    );
}

#[test]
fn pages_hold_one_hundred_resources_and_the_cursor_walks_them_all_once() {
    let n = 2 * PAGE_SIZE as u32 + 50;
    let rows: Vec<_> = (0..n)
        .map(|i| row(i, 1000 + i, (u64::from(i / 3), i % 3), "1", 1))
        .collect();
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let p = page(rows.clone(), false, cursor.as_deref());
        assert_eq!(p.total_count, u64::from(n));
        assert!(p.items.len() <= PAGE_SIZE);
        seen.extend(resource_order(&p));
        match p.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let all = resource_order(&page(rows.clone(), false, None));
    assert_eq!(all.len(), PAGE_SIZE);
    assert_eq!(seen.len(), n as usize);
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), n as usize);
    // Newest first across pages: the first resource of all is the newest one.
    assert_eq!(seen[0], addr(n - 1));
}

#[test]
fn a_resource_with_more_than_a_page_of_vaults_gives_a_vault_cursor() {
    let rows: Vec<_> = (0..PAGE_SIZE as u32 + 1)
        .map(|i| row(1, i, (u64::from(i), 0), "1", 1))
        .collect();
    let p = page(rows, true, None);
    let FungibleItem::Vault { vaults, .. } = &p.items[0] else {
        panic!("per vault");
    };
    assert_eq!(vaults.items.len(), PAGE_SIZE);
    assert_eq!(vaults.total_count, PAGE_SIZE as u64 + 1);
    assert!(vaults.next_cursor.is_some());
}

#[test]
fn a_cursor_this_route_did_not_give_is_refused() {
    for bad in ["", "zz", "00", &"00".repeat(41)] {
        assert_eq!(
            page_from_rows(
                vec![row(1, 1, (1, 0), "1", 1)],
                &enc(),
                state(),
                &FungiblesRequest {
                    owner: owner(),
                    address: "a",
                    per_vault: false,
                    cursor: Some(bad),
                },
            ),
            Err(FungiblesError::BadCursor),
            "{bad}"
        );
    }
}

/// The recorded answers (outside the repository, `RADIXD_RECORDINGS` = the `gateway-recordings`
/// folder): each one whole on a page is rebuilt from its own vaults, and the JSON must be the
/// Gateway's, byte for byte once parsed (field names, nesting, amounts' text, left-out fields).
#[test]
fn recorded_answers_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let mut checked = 0;
    for entry in walk(std::path::Path::new(&root)) {
        if !entry.ends_with("stokenet/state__entity__page__fungibles.jsonl.gz")
            && !entry.ends_with("mainnet/state__entity__page__fungibles.jsonl.gz")
        {
            continue;
        }
        let network = if entry.to_string_lossy().contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        for line in gunzip_lines(&entry) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            if rebuild_and_compare(&network, &record) {
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no recorded answer checked");
    println!("recorded fungibles answers equal: {checked}");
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

#[test]
fn the_vaults_route_walks_a_resource_s_vaults_from_the_fungibles_page_s_vault_cursor() {
    let n = 2 * PAGE_SIZE as u32 + 7;
    let mut rows: Vec<_> = (0..n)
        .map(|i| row(1, i, (u64::from(i / 2), i % 2), "1", 1))
        .collect();
    // Another resource's vault is not listed.
    rows.push(row(2, 9999, (1, 0), "5", 1));
    let first = page(rows.clone(), true, None);
    let FungibleItem::Vault { vaults, .. } = first
        .items
        .iter()
        .find(|i| matches!(i, FungibleItem::Vault { resource_address, .. } if *resource_address == addr(1)))
        .unwrap()
    else {
        panic!("per vault");
    };
    let mut seen: Vec<String> = vaults
        .items
        .iter()
        .map(|v| v.vault_address.clone())
        .collect();
    let mut cursor = vaults.next_cursor.clone();
    while let Some(c) = cursor {
        let p = vaults_page_from_rows(
            rows.clone(),
            &enc(),
            state(),
            (
                &owner(),
                &node(EntityType::GlobalFungibleResourceManager, 1),
            ),
            Some(&c),
        )
        .unwrap();
        assert_eq!(p.total_count, u64::from(n));
        assert_eq!(p.resource_address, addr(1));
        seen.extend(p.items.iter().map(|v| v.vault_address.clone()));
        cursor = p.next_cursor;
    }
    assert_eq!(seen.len(), n as usize);
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), n as usize);
}

/// The recorded fungible-vaults answers that fit a page, rebuilt from their own vaults.
#[test]
fn recorded_vault_pages_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let mut checked = 0;
    for entry in walk(std::path::Path::new(&root)) {
        let name = entry.to_string_lossy().into_owned();
        if !name.ends_with("state__entity__page__fungible-vaults.jsonl.gz") {
            continue;
        }
        let network = if name.contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        let dec = AddressBech32Decoder::new(&network);
        let node_of = |a: &serde_json::Value| -> NodeId {
            let (_, bytes) = dec.validate_and_decode(a.as_str().unwrap()).unwrap();
            NodeId(bytes.try_into().unwrap())
        };
        for line in gunzip_lines(&entry) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            let response = &record["response"];
            if response.get("ledger_state").is_none()
                || response.get("next_cursor").is_some()
                || record["request"].get("cursor").is_some()
            {
                continue;
            }
            let owner = node_of(&response["address"]);
            let resource = node_of(&response["resource_address"]);
            let mut key = u64::MAX / 2;
            let rows = response["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    key -= 1;
                    VaultRow {
                        resource,
                        vault: node_of(&v["vault_address"]),
                        created: (key, 0),
                        amount: Decimal::try_from(v["amount"].as_str().unwrap()).unwrap(),
                        last_updated: v["last_updated_at_state_version"].as_u64().unwrap(),
                    }
                })
                .collect();
            let ls = &response["ledger_state"];
            let ours = vaults_page_from_rows(
                rows,
                &AddressBech32Encoder::new(&network),
                LedgerState {
                    network: ls["network"].as_str().unwrap().into(),
                    state_version: ls["state_version"].as_u64().unwrap(),
                    proposer_round_timestamp: ls["proposer_round_timestamp"]
                        .as_str()
                        .unwrap()
                        .into(),
                    epoch: ls["epoch"].as_u64().unwrap(),
                    round: ls["round"].as_u64().unwrap(),
                },
                (&owner, &resource),
                None,
            )
            .unwrap();
            assert_eq!(&serde_json::to_value(&ours).unwrap(), response);
            checked += 1;
        }
    }
    assert!(checked > 0, "no recorded vault page checked");
    println!("recorded fungible-vaults answers equal: {checked}");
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

#[test]
fn amounts_are_exact_to_the_atto_and_a_sum_past_the_largest_is_refused() {
    let max = Decimal::MAX.to_string();
    // One atto and the largest balance come out as they are, no rounding.
    assert_eq!(
        global_amount(vec![row(2, 3, (5, 0), "0.000000000000000001", 9)]).unwrap(),
        "0.000000000000000001"
    );
    assert_eq!(
        global_amount(vec![row(2, 3, (5, 0), &max, 9)]).unwrap(),
        "3138550867693340381917894711603833208051.177722232017256447"
    );
    // Attos add exactly: 0.1 + 0.2 is 0.3, and 1 atto + 2 attos is 3 attos.
    assert_eq!(
        global_amount(vec![
            row(2, 3, (5, 0), "0.1", 9),
            row(2, 4, (6, 0), "0.2", 9)
        ])
        .unwrap(),
        "0.3"
    );
    assert_eq!(
        global_amount(vec![
            row(2, 3, (5, 0), "0.000000000000000001", 9),
            row(2, 4, (6, 0), "0.000000000000000002", 9)
        ])
        .unwrap(),
        "0.000000000000000003"
    );
    // Past the largest Decimal the sum is refused, never wrapped round to a negative.
    assert!(matches!(
        global_amount(vec![
            row(2, 3, (5, 0), &max, 9),
            row(2, 4, (6, 0), "0.000000000000000001", 9)
        ]),
        Err(FungiblesError::Overflow)
    ));
}
