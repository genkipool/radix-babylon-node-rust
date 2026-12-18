//! Where the time of `explicit_metadata` over many resources goes, stage by stage, on a real
//! index: address decoding, the raw reverse seeks, the whole lookup, and its JSON.
//! `meta_cost_lab <index> <stokenet|mainnet> <resources file> <rounds> [key...]` (one resource
//! address per line; keys default to `name symbol`; opens the index: stop anything else using
//! it). Prints microseconds per round for each stage and per resource.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::time::Instant;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::data::scrypto::scrypto_encode;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::NodeId;
use radixd_api_compat::details::explicit_metadata;
use radixd_index_store::{Store, Table};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, index, network, file, rounds, ..] = args.as_slice() else {
        return Err(
            "usage: meta_cost_lab <index> <network> <resources file> <rounds> [key...]".into(),
        );
    };
    let network = match network.as_str() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => return Err(format!("unknown network {other}")),
    };
    let rounds: u32 = rounds.parse().map_err(|e| format!("{e}"))?;
    let names: Vec<String> = if args.len() > 5 {
        args[5..].to_vec()
    } else {
        vec!["name".into(), "symbol".into()]
    };
    let keys: Vec<(String, Vec<u8>)> = names
        .iter()
        .map(|n| (n.clone(), scrypto_encode(n).unwrap_or_default()))
        .collect();
    let enc = AddressBech32Encoder::new(&network);
    let dec = AddressBech32Decoder::new(&network);
    let text = std::fs::read_to_string(file).map_err(|e| format!("{e}"))?;
    let addresses: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let store = Store::open(std::path::Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let at = store
        .cursor()
        .map_err(|e| format!("{e:?}"))?
        .ok_or("empty index")?;
    let decode = |a: &str| -> NodeId {
        let b = dec
            .validate_and_decode(a)
            .map(|(_, b)| b)
            .unwrap_or_default();
        NodeId(b.try_into().unwrap_or([0; 30]))
    };
    let nodes: Vec<NodeId> = addresses.iter().map(|a| decode(a)).collect();
    let n = nodes.len();
    let stage = |label: &str, f: &mut dyn FnMut() -> u64| {
        f(); // warm the block cache
        let t = Instant::now();
        let mut sink = 0;
        for _ in 0..rounds {
            sink += f();
        }
        let us = t.elapsed().as_secs_f64() * 1e6 / f64::from(rounds);
        println!(
            "{label}\t{us:.0} us/round\t{:.2} us/resource\t({sink})",
            us / n as f64
        );
    };
    println!("resources {n}, keys {names:?}, at {at}, rounds {rounds}");
    stage("decode", &mut || {
        addresses.iter().map(|a| u64::from(decode(a).0[0])).sum()
    });
    stage("raw seeks", &mut || {
        let mut c = 0;
        for node in &nodes {
            for (_, key) in &keys {
                let probe = [node.as_bytes(), key, &at.to_be_bytes()].concat();
                c += u64::from(
                    store
                        .last_at_or_before(Table::MetadataEntry, &probe)
                        .ok()
                        .flatten()
                        .is_some(),
                );
            }
        }
        c
    });
    stage("reused seeks", &mut || {
        let mut seeker = store.seeker(Table::MetadataEntry);
        let mut c = 0;
        for node in &nodes {
            for (_, key) in &keys {
                let probe = [node.as_bytes(), key, &at.to_be_bytes()].concat();
                c += u64::from(seeker.last_at_or_before(&probe).ok().flatten().is_some());
            }
        }
        c
    });
    stage("explicit_metadata", &mut || {
        nodes
            .iter()
            .map(|node| {
                explicit_metadata(&store, &enc, node, &keys, at).map_or(0, |m| m.total_count)
            })
            .sum()
    });
    stage("explicit_metadata + to_value", &mut || {
        nodes
            .iter()
            .map(|node| {
                explicit_metadata(&store, &enc, node, &keys, at)
                    .ok()
                    .and_then(|m| serde_json::to_value(m).ok())
                    .map_or(0, |v| v.to_string().len() as u64)
            })
            .sum()
    });
    Ok(())
}
