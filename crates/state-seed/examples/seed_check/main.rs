//! Checks a seeded index against the node: every account's balance of every resource it holds a
//! vault of, summed from the seeded vaults, must equal the node's LTS answer, except for accounts
//! whose balances changed after the seed's tip (read from the LTS outcome stream). Also lists fungible vaults
//! that have a balance but no owner row.
//! `seed_check <index dir> <core api url> <network: mainnet|stokenet> [max accounts]`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use radix_common::address::AddressBech32Encoder;
use radix_common::math::{Decimal, I192};
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radixd_index_store::{Store, Table, decode_vault_balance};
use serde_json::{Value, json};

mod gateway;

use gateway::compare_with_gateway;

fn post(agent: &ureq::Agent, url: &str, body: &Value) -> Result<Value, String> {
    let mut response = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|e| format!("{url}: {e}"))?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn node_of(bytes: &[u8]) -> Result<NodeId, String> {
    bytes
        .try_into()
        .map(NodeId)
        .map_err(|_| format!("not a node id: {}", hex::encode(bytes)))
}

fn decimal_of(value: &[u8]) -> Result<Decimal, String> {
    let (attos, _) = decode_vault_balance(value).ok_or("a malformed vault balance")?;
    Ok(Decimal::from_attos(I192::from_le_bytes(&attos)))
}

type Balances = BTreeMap<String, Decimal>;

/// Account → resource → summed balance, from the seeded tables.
fn seeded_accounts(
    store: &Store,
    enc: &AddressBech32Encoder,
) -> Result<(BTreeMap<String, Balances>, Vec<NodeId>), String> {
    let mut owned_vaults = BTreeSet::new();
    let mut accounts: BTreeMap<String, Balances> = BTreeMap::new();
    for (key, _) in store
        .scan_prefix(Table::EntityVault, b"")
        .map_err(|e| format!("{e:?}"))?
    {
        let (owner, rest) = key.split_at_checked(30).ok_or("short owner row")?;
        let (resource, vault) = rest.split_at_checked(30).ok_or("short owner row")?;
        let (owner, resource, vault) = (node_of(owner)?, node_of(resource)?, node_of(vault)?);
        owned_vaults.insert(vault);
        let is_account = matches!(
            owner.entity_type(),
            Some(
                EntityType::GlobalAccount
                    | EntityType::GlobalPreallocatedSecp256k1Account
                    | EntityType::GlobalPreallocatedEd25519Account
            )
        );
        if !is_account {
            continue;
        }
        let Some(attos) = store
            .lookup(Table::VaultBalance, vault.as_bytes())
            .map_err(|e| format!("{e:?}"))?
        else {
            continue;
        };
        let account = enc.encode(owner.as_bytes()).map_err(|e| format!("{e:?}"))?;
        let resource = enc
            .encode(resource.as_bytes())
            .map_err(|e| format!("{e:?}"))?;
        let sum = accounts
            .entry(account)
            .or_default()
            .entry(resource)
            .or_default();
        *sum = sum
            .checked_add(decimal_of(&attos)?)
            .ok_or("balance sum overflows")?;
    }
    let mut orphans = Vec::new();
    for (vault, _) in store
        .scan_prefix(Table::VaultBalance, b"")
        .map_err(|e| format!("{e:?}"))?
    {
        let vault = node_of(&vault)?;
        if !owned_vaults.contains(&vault) {
            orphans.push(vault);
        }
    }
    Ok((accounts, orphans))
}

/// Entities whose fungible balances changed in `from..=to`.
fn changed_since(
    agent: &ureq::Agent,
    api: &str,
    network: &str,
    from: u64,
    to: u64,
) -> Result<BTreeSet<String>, String> {
    let mut changed = BTreeSet::new();
    let mut next = from;
    while next <= to {
        let page = post(
            agent,
            &format!("{api}/core/lts/stream/transaction-outcomes"),
            &json!({"network": network, "from_state_version": next, "limit": 1000}),
        )?;
        let outcomes = page["committed_transaction_outcomes"]
            .as_array()
            .ok_or("no outcomes")?;
        if outcomes.is_empty() {
            break;
        }
        for o in outcomes {
            next = o["state_version"].as_u64().ok_or("no state_version")? + 1;
            for c in o["fungible_entity_balance_changes"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if let Some(a) = c["entity_address"].as_str() {
                    changed.insert(a.to_owned());
                }
            }
        }
    }
    Ok(changed)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let mut gateway = None;
    let (index, api, network, max) = match args.as_slice() {
        [_, i, a, n] => (i, a.trim_end_matches('/'), n.as_str(), usize::MAX),
        [_, i, a, n, m] => (
            i,
            a.trim_end_matches('/'),
            n.as_str(),
            m.parse().map_err(|_| "max")?,
        ),
        [_, i, a, n, m, g] => {
            gateway = Some(g.trim_end_matches('/').to_owned());
            (
                i,
                a.trim_end_matches('/'),
                n.as_str(),
                m.parse().map_err(|_| "max")?,
            )
        }
        _ => {
            return Err(
                "usage: seed_check <index dir> <core api> <network> [max accounts [gateway url]]"
                    .into(),
            );
        }
    };
    let definition = match network {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        _ => return Err("network: mainnet or stokenet".into()),
    };
    let enc = AddressBech32Encoder::new(&definition);
    let store = Store::open(Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let tip = store
        .cursor()
        .map_err(|e| format!("{e:?}"))?
        .ok_or("index not seeded")?;
    let (accounts, orphans) = seeded_accounts(&store, &enc)?;
    println!(
        "tip {tip}; {} accounts with balances seeded",
        accounts.len()
    );
    for o in &orphans {
        let parent = store
            .lookup(Table::Parent, o.as_bytes())
            .map_err(|e| format!("{e:?}"))?;
        println!(
            "vault with a balance and no owner row: {} parent {:?}",
            enc.encode(o.as_bytes()).unwrap_or_default(),
            parent.map(hex::encode)
        );
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let (mut same, mut differ, mut newest, mut pairs) = (0usize, Vec::new(), tip, 0usize);
    for (account, seeded) in accounts.iter().take(max) {
        let mut equal = true;
        for (resource, ours) in seeded {
            let answer = post(
                &agent,
                &format!("{api}/core/lts/state/account-fungible-resource-balance"),
                &json!({"network": network, "account_address": account, "resource_address": resource}),
            )?;
            pairs += 1;
            newest = newest.max(answer["state_version"].as_u64().unwrap_or(tip));
            let amount = answer["fungible_resource_balance"]["amount"]
                .as_str()
                .ok_or_else(|| format!("{account} {resource}: no amount in {answer}"))?;
            let theirs = Decimal::try_from(amount).map_err(|e| format!("{account}: {e:?}"))?;
            if theirs != *ours {
                equal = false;
            }
        }
        if equal {
            same += 1;
        } else {
            differ.push(account.clone());
        }
    }
    println!("{pairs} account-resource pairs asked");
    let changed = changed_since(&agent, api, network, tip + 1, newest)?;
    let (explained, unexplained): (Vec<_>, Vec<_>) =
        differ.iter().partition(|a| changed.contains(*a));
    println!(
        "checked {} accounts: {same} equal, {} differ ({} changed after the tip, {} unexplained); node moved {tip} -> {newest}",
        same + differ.len(),
        differ.len(),
        explained.len(),
        unexplained.len()
    );
    for a in unexplained {
        println!("UNEXPLAINED {a}");
    }
    if let Some(gateway) = gateway {
        compare_with_gateway(&store, &enc, &agent, &gateway, api, network, tip, max)?;
    }
    Ok(())
}
