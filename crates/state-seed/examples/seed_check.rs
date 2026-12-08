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
use radixd_index_store::{Store, Table, decode_entity_vault, decode_vault_balance};
use serde_json::{Value, json};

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

/// When a vault was created: (version, place among the vaults that transaction created).
type Placed = (u64, u32);

/// A seeded vault: (created, vault, amount, last updated at).
type SeededVault = (Placed, NodeId, Decimal, u64);

/// One account's fungibles as the Gateway's `aggregation_level: Vault` page lists them:
/// (resource, [(vault, amount, last updated)]) in the page's order.
type VaultPage = Vec<(String, Vec<(String, Decimal, u64)>)>;

/// The same page built from the seeded tables: resources and vaults ordered by creation
/// version, newest first (the Gateway's "first seen" order; ties keep vault-address order).
fn seeded_page(
    store: &Store,
    enc: &AddressBech32Encoder,
    owner: &NodeId,
) -> Result<VaultPage, String> {
    let mut by_resource: BTreeMap<NodeId, Vec<SeededVault>> = BTreeMap::new();
    for (key, value) in store
        .scan_prefix(Table::EntityVault, owner.as_bytes())
        .map_err(|e| format!("{e:?}"))?
    {
        let resource = node_of(key.get(30..60).ok_or("short row")?)?;
        let vault = node_of(key.get(60..90).ok_or("short row")?)?;
        let created = decode_entity_vault(&value).ok_or("bad entity_vault value")?;
        let Some(balance) = store
            .lookup(Table::VaultBalance, vault.as_bytes())
            .map_err(|e| format!("{e:?}"))?
        else {
            continue;
        };
        let (_, updated) = decode_vault_balance(&balance).ok_or("bad balance")?;
        by_resource.entry(resource).or_default().push((
            created,
            vault,
            decimal_of(&balance)?,
            updated,
        ));
    }
    // The Gateway orders by (first seen, row id) descending; row ids follow the receipt's
    // order within a transaction, so (creation version, place) orders the same way.
    let mut resources: Vec<((u64, u32), NodeId, Vec<SeededVault>)> = by_resource
        .into_iter()
        .map(|(r, mut vaults)| {
            vaults.sort_by_key(|v| std::cmp::Reverse(v.0));
            let first_seen = vaults.iter().map(|v| v.0).min().unwrap_or((0, 0));
            (first_seen, r, vaults)
        })
        .collect();
    resources.sort_by_key(|r| std::cmp::Reverse(r.0));
    resources
        .into_iter()
        .map(|(_, r, vaults)| {
            Ok((
                enc.encode(r.as_bytes()).map_err(|e| format!("{e:?}"))?,
                vaults
                    .into_iter()
                    .map(|(_, v, amount, updated)| {
                        Ok((
                            enc.encode(v.as_bytes()).map_err(|e| format!("{e:?}"))?,
                            amount,
                            updated,
                        ))
                    })
                    .collect::<Result<_, String>>()?,
            ))
        })
        .collect()
}

/// The creation version of each of `owner`'s vaults, for looking into order ties.
fn created_versions(
    store: &Store,
    enc: &AddressBech32Encoder,
    owner: &NodeId,
) -> Result<Vec<(String, Placed)>, String> {
    let mut out = Vec::new();
    for (key, value) in store
        .scan_prefix(Table::EntityVault, owner.as_bytes())
        .map_err(|e| format!("{e:?}"))?
    {
        let vault = node_of(key.get(60..90).ok_or("short row")?)?;
        let created = decode_entity_vault(&value).ok_or("bad entity_vault value")?;
        out.push((
            enc.encode(vault.as_bytes()).map_err(|e| format!("{e:?}"))?,
            created,
        ));
    }
    Ok(out)
}

fn gateway_page(
    agent: &ureq::Agent,
    gateway: &str,
    account: &str,
) -> Result<(u64, VaultPage, bool), String> {
    let answer = post(
        agent,
        &format!("{gateway}/state/entity/page/fungibles"),
        &json!({"address": account, "aggregation_level": "Vault", "limit_per_page": 100}),
    )?;
    let at = answer["ledger_state"]["state_version"]
        .as_u64()
        .ok_or("no ledger_state")?;
    // The Gateway pages resources (and each resource's vaults): a page with a cursor holds
    // only part of the account.
    let mut truncated = !answer["next_cursor"].is_null();
    let mut page = Vec::new();
    for item in answer["items"].as_array().into_iter().flatten() {
        truncated |= !item["vaults"]["next_cursor"].is_null();
        let resource = item["resource_address"].as_str().unwrap_or("?").to_owned();
        let mut vaults = Vec::new();
        for v in item["vaults"]["items"].as_array().into_iter().flatten() {
            vaults.push((
                v["vault_address"].as_str().unwrap_or("?").to_owned(),
                Decimal::try_from(v["amount"].as_str().unwrap_or("x"))
                    .map_err(|e| format!("{e:?}"))?,
                v["last_updated_at_state_version"].as_u64().unwrap_or(0),
            ));
        }
        page.push((resource, vaults));
    }
    Ok((at, page, truncated))
}

/// Compares, for up to `max` accounts unchanged since the tip, the seeded page with the
/// Gateway's: amounts, last-updated versions and the order of resources and vaults.
#[allow(clippy::too_many_arguments, reason = "a lab tool's plumbing")]
fn compare_with_gateway(
    store: &Store,
    enc: &AddressBech32Encoder,
    agent: &ureq::Agent,
    gateway: &str,
    api: &str,
    network: &str,
    tip: u64,
    max: usize,
) -> Result<(), String> {
    let mut owners = BTreeSet::new();
    for (key, _) in store
        .scan_prefix(Table::EntityVault, b"")
        .map_err(|e| format!("{e:?}"))?
    {
        let owner = node_of(key.get(..30).ok_or("short row")?)?;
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
    let mut pages = Vec::new();
    let mut newest = tip;
    for owner in owners.iter().take(max) {
        let account = enc.encode(owner.as_bytes()).map_err(|e| format!("{e:?}"))?;
        let (at, page, truncated) = gateway_page(agent, gateway, &account)?;
        newest = newest.max(at);
        pages.push((owner, account, page, truncated));
    }
    let changed = changed_since(agent, api, network, tip + 1, newest)?;
    let (mut equal, mut order_only, mut versions_only, mut other, mut skipped) = (0, 0, 0, 0, 0);
    let (mut partial_same, mut partial_differ) = (0, 0);
    for (owner, account, theirs, truncated) in pages {
        if changed.contains(&account) {
            skipped += 1;
            continue;
        }
        let ours = seeded_page(store, enc, owner)?;
        if truncated {
            // Only part of the account: every vault the Gateway shows must be ours, equal.
            let mine: BTreeMap<&String, (&Decimal, u64)> = ours
                .iter()
                .flat_map(|(_, v)| v.iter().map(|(a, d, u)| (a, (d, *u))))
                .collect();
            let bad: Vec<_> = theirs
                .iter()
                .flat_map(|(_, v)| v.iter())
                .filter(|(a, d, u)| mine.get(a) != Some(&(d, *u)))
                .map(|(a, d, u)| (a, d, u, mine.get(a)))
                .collect();
            if bad.is_empty() {
                partial_same += 1;
            } else {
                partial_differ += 1;
                println!("PARTIAL {account}: {bad:?}");
            }
            continue;
        }
        if ours == theirs {
            equal += 1;
            continue;
        }
        let sorted = |p: &VaultPage| {
            let mut p = p.clone();
            p.iter_mut()
                .for_each(|(_, v)| v.sort_by(|a, b| a.0.cmp(&b.0)));
            p.sort_by(|a, b| a.0.cmp(&b.0));
            p
        };
        let strip = |p: &VaultPage| -> Vec<(String, Vec<(String, Decimal)>)> {
            sorted(p)
                .into_iter()
                .map(|(r, v)| (r, v.into_iter().map(|(a, d, _)| (a, d)).collect()))
                .collect()
        };
        if sorted(&ours) == sorted(&theirs) {
            order_only += 1;
            println!(
                "ORDER {account}\n  ours   {ours:?}\n  theirs {theirs:?}\n  created {:?}",
                created_versions(store, enc, owner)?
            );
        } else if strip(&ours) == strip(&theirs) {
            versions_only += 1;
            println!("VERSIONS {account}\n  ours   {ours:?}\n  theirs {theirs:?}");
        } else {
            other += 1;
            println!("DIFFER {account}\n  ours   {ours:?}\n  theirs {theirs:?}");
        }
    }
    println!(
        "gateway: {equal} pages identical, {order_only} differ only in order, {versions_only} only in versions, {other} otherwise; paged accounts: {partial_same} with every shown vault equal, {partial_differ} not; {skipped} skipped (changed after the tip, gateway at {newest})"
    );
    Ok(())
}
