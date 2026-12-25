//! Compares the seeded fungible vault pages with the Gateway's `aggregation_level: Vault` pages.

use std::collections::BTreeMap;

use radix_common::address::AddressBech32Encoder;
use radix_common::math::Decimal;
use radix_common::prelude::*;
use radixd_index_store::{Rows, Store, Table, decode_entity_vault, decode_vault_balance};
use serde_json::json;

use super::{changed_since, decimal_of, node_of, post};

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
pub(super) fn compare_with_gateway(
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
