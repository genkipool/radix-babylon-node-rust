//! Lab check: the fungibles page built from a seeded index against the live Gateway's, for up
//! to N accounts with fewer than a page of resources and nothing changed since the index's tip.
//!
//! `fungibles_live <index> <gateway url> <stokenet|mainnet> <N>` (a plain-HTTP Gateway URL;
//! use the lab proxy for HTTPS). Compares `total_count` and `items` as JSON, both aggregation
//! levels; prints the first differences.

#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a lab tool"
)]

use std::collections::BTreeSet;
use std::path::Path;

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radix_common::types::{EntityType, NodeId};
use radixd_api_compat::fungibles::{VaultRow, page_from_rows, vault_rows};
use radixd_api_compat::{FungiblesRequest, LedgerState};
use radixd_index_store::{Rows, Store, Table};
use serde_json::{Value, json};

fn post(agent: &ureq::Agent, url: &str, body: &Value) -> Value {
    let mut response = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .expect("request");
    let bytes = response
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .expect("body");
    serde_json::from_slice(&bytes).expect("json")
}

/// Items with their vault lists sorted, then sorted themselves: equal when only order differs.
fn sorted(items: &Value) -> Vec<String> {
    let mut out: Vec<String> = items
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| {
            let mut i = i.clone();
            if let Some(v) = i["vaults"]["items"].as_array_mut() {
                v.sort_by_key(ToString::to_string);
            }
            i.to_string()
        })
        .collect();
    out.sort();
    out
}

/// The entity's fungible vaults.
fn rows_of(store: &Store, owner: &NodeId) -> Vec<VaultRow> {
    vault_rows(&store.view(), owner, EntityType::InternalFungibleVault).expect("rows")
}

/// Whether two of the entity's vaults were created in one transaction whose receipt is pruned
/// (their places unknown): the one order the index cannot know.
fn has_unknown_tie(store: &Store, owner: &NodeId) -> bool {
    let rows = rows_of(store, owner);
    let mut versions: Vec<u64> = rows
        .iter()
        .filter(|r| r.created.1 == radixd_index_store::CREATION_ORDER_UNKNOWN)
        .map(|r| r.created.0)
        .collect();
    versions.sort_unstable();
    versions.windows(2).any(|w| w[0] == w[1])
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, index, gateway, network, max] = args.as_slice() else {
        println!("usage: fungibles_live <index> <gateway> <stokenet|mainnet> <N>");
        return;
    };
    let max: usize = max.parse().expect("N");
    let network = if network == "mainnet" {
        NetworkDefinition::mainnet()
    } else {
        NetworkDefinition::stokenet()
    };
    let enc = AddressBech32Encoder::new(&network);
    let store = Store::open(Path::new(index), false).expect("index");
    let tip = store.cursor().expect("cursor").expect("a seeded index");
    let state = radixd_api_compat::ledger_state(&store.view(), "")
        .expect("ledger state")
        .expect("a round");
    println!(
        "index ledger state: {}",
        serde_json::to_string(&state).unwrap()
    );
    if max == 0 {
        return;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();

    let mut owners = BTreeSet::new();
    for (key, _) in store.scan_prefix(Table::EntityVault, b"").expect("scan") {
        let owner = NodeId(key[..30].try_into().unwrap());
        if matches!(
            owner.entity_type(),
            Some(
                EntityType::GlobalAccount
                    | EntityType::GlobalPreallocatedSecp256k1Account
                    | EntityType::GlobalPreallocatedEd25519Account
            )
        ) {
            owners.insert(owner);
        }
    }
    let (mut same, mut order_only, mut differ, mut skipped) = (0, 0, 0, 0);
    let mut unexplained = 0;
    for owner in owners.iter().take(max) {
        let address = enc.encode(owner.as_bytes()).unwrap();
        for level in ["Global", "Vault"] {
            let theirs = post(
                &agent,
                &format!("{gateway}/state/entity/page/fungibles"),
                &json!({"address": address, "aggregation_level": level}),
            );
            let at = theirs["ledger_state"]["state_version"]
                .as_u64()
                .unwrap_or(0);
            // Anything newer than the index on this account shows in the newest version used.
            let newest_update = theirs["items"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|i| {
                    let mut v = vec![i["last_updated_at_state_version"].as_u64().unwrap_or(0)];
                    v.extend(
                        i["vaults"]["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|x| x["last_updated_at_state_version"].as_u64().unwrap_or(0)),
                    );
                    v
                })
                .max()
                .unwrap_or(0);
            if newest_update > tip || theirs.get("next_cursor").is_some() {
                skipped += 1;
                continue;
            }
            let ours = page_from_rows(
                rows_of(&store, owner),
                &enc,
                LedgerState {
                    network: String::new(),
                    state_version: at,
                    proposer_round_timestamp: String::new(),
                    epoch: 0,
                    round: 0,
                },
                &FungiblesRequest {
                    owner: *owner,
                    address: &address,
                    per_vault: level == "Vault",
                    cursor: None,
                },
            )
            .expect("page");
            let ours = serde_json::to_value(&ours).unwrap();
            if ours["items"] == theirs["items"] && ours["total_count"] == theirs["total_count"] {
                same += 1;
            } else if sorted(&ours["items"]) == sorted(&theirs["items"]) {
                order_only += 1;
                if !has_unknown_tie(&store, owner) {
                    unexplained += 1;
                    println!("ORDER WITHOUT AN UNKNOWN TIE {address} {level}");
                }
            } else {
                differ += 1;
                if differ <= 5 {
                    println!(
                        "DIFFER {address} {level}\n  ours   {}\n  theirs {}",
                        ours["items"], theirs["items"]
                    );
                }
            }
        }
    }
    println!(
        "fungibles pages equal to the Gateway's: {same}; only in order: {order_only} ({unexplained} of them without a tie of unknown places); different: {differ}; skipped (paged or changed after the index tip {tip}): {skipped}"
    );
}
