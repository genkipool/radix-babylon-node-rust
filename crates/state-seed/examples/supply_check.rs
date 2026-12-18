//! Compares the supply totals a seed wrote (`resource_supply` rows) with the Gateway's
//! `total_supply`, `total_minted` and `total_burned` at the seed's tip, resources with burns
//! first. Amounts are compared as whole attos, never through `Decimal`.
//!
//! Usage: `supply_check <index dir> <gateway url> <network> [max resources]`
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::path::Path;
use std::time::Duration;

use radix_common::address::AddressBech32Encoder;
use radix_common::math::{CheckedAdd, CheckedMul, U256};
use radix_common::network::NetworkDefinition;
use radixd_index_store::{SUPPLY_FROM_GENESIS, Store, Table};
use radixd_ingest::Supply;
use serde_json::{Value, json};

/// The Gateway's limit of addresses in one entity details request.
const BATCH: usize = 20;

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

/// A Gateway decimal string ("12", "0.5") as attos.
fn attos_of(text: &str) -> Result<U256, String> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if fraction.len() > 18 || whole.is_empty() {
        return Err(format!("not an amount: {text}"));
    }
    let digits = format!("{whole}{fraction:0<18}");
    let mut out = U256::ZERO;
    for c in digits.chars() {
        let d = c
            .to_digit(10)
            .ok_or_else(|| format!("not an amount: {text}"))?;
        out = out
            .checked_mul(U256::from(10u8))
            .and_then(|v| v.checked_add(U256::from(d)))
            .ok_or_else(|| format!("too large: {text}"))?;
    }
    Ok(out)
}

struct Row {
    address: String,
    version: u64,
    supply: Supply,
}

fn seeded(store: &Store, enc: &AddressBech32Encoder) -> Result<Vec<Row>, String> {
    let mut rows = Vec::new();
    for (key, value) in store
        .rows_from(Table::ResourceSupply, &[], usize::MAX)
        .map_err(|e| format!("{e:?}"))?
    {
        let (resource, version) = key.split_at_checked(30).ok_or("short supply row")?;
        let version = u64::from_be_bytes(version.try_into().map_err(|_| "short version")?);
        let supply = Supply::from_bytes(&value).ok_or("malformed supply row")?;
        let address = enc.encode(resource).map_err(|e| format!("{e:?}"))?;
        rows.push(Row {
            address,
            version,
            supply,
        });
    }
    Ok(rows)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (index, gateway, network, max) = match args.as_slice() {
        [_, i, g, n] => (i, g.trim_end_matches('/'), n.as_str(), usize::MAX),
        [_, i, g, n, m] => (
            i,
            g.trim_end_matches('/'),
            n.as_str(),
            m.parse().map_err(|_| "max")?,
        ),
        _ => {
            return Err(
                "usage: supply_check <index dir> <gateway url> <network> [max resources]".into(),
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
    let marked = store
        .lookup(Table::Checkpoint, SUPPLY_FROM_GENESIS)
        .map_err(|e| format!("{e:?}"))?
        .is_some();
    let mut rows = seeded(&store, &enc)?;
    let burned = rows
        .iter()
        .filter(|r| r.supply.burned != U256::ZERO)
        .count();
    println!(
        "tip {tip}; from genesis {marked}; {} resources, {burned} with burns",
        rows.len()
    );
    if let Some(late) = rows.iter().find(|r| r.version > tip) {
        return Err(format!(
            "{} has a row after the tip: {}",
            late.address, late.version
        ));
    }
    // Burns first: they are where a wrong sum would show.
    rows.sort_by_key(|r| r.supply.burned == U256::ZERO);
    rows.truncate(max);

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let (mut same, mut differ) = (0usize, 0usize);
    for batch in rows.chunks(BATCH) {
        let addresses: Vec<&str> = batch.iter().map(|r| r.address.as_str()).collect();
        let answer = post(
            &agent,
            &format!("{gateway}/state/entity/details"),
            &json!({"addresses": addresses, "at_ledger_state": {"state_version": tip}}),
        )?;
        let items = answer["items"]
            .as_array()
            .ok_or_else(|| format!("{answer}"))?;
        for row in batch {
            let item = items
                .iter()
                .find(|i| i["address"] == row.address.as_str())
                .ok_or_else(|| format!("{}: not answered", row.address))?;
            let details = &item["details"];
            let field = |name: &str| -> Result<U256, String> {
                attos_of(
                    details[name]
                        .as_str()
                        .ok_or_else(|| format!("{}: no {name} in {details}", row.address))?,
                )
            };
            let ours = (
                row.supply.total().ok_or("burned more than minted")?,
                row.supply.minted,
                row.supply.burned,
            );
            let theirs = (
                field("total_supply")?,
                field("total_minted")?,
                field("total_burned")?,
            );
            if ours == theirs {
                same += 1;
            } else {
                differ += 1;
                println!(
                    "DIFFER {} (row at {}): ours {ours:?} gateway {theirs:?}",
                    row.address, row.version
                );
            }
        }
    }
    println!("checked {}: {same} equal, {differ} differ", same + differ);
    Ok(())
}
