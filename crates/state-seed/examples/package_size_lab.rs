//! Sizes what a node's state holds for packages, per partition: substates, key and value bytes,
//! and the largest value, to weigh copying a partition (such as the code) into the index.
//! `package_size_lab <node db> <secondary dir> <stokenet|mainnet> <package_lab listing>`
//! (the listing's first column is the package address).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::Path;

use radix_common::address::AddressBech32Decoder;
use radix_common::crypto::hash;
use radix_common::network::NetworkDefinition;
use radixd_state_seed::node_db::{NodeDb, SUBSTATES};

/// `SpreadPrefixKeyMapper`'s key: its length byte, the node id's hash prefix, the node id.
fn node_prefix(node: &[u8]) -> Vec<u8> {
    [&[50u8][..], &hash(node).0[..20], node].concat()
}

#[derive(Default)]
struct Sizes {
    substates: u64,
    key_bytes: u64,
    value_bytes: u64,
    largest: u64,
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, db, sec, network, listing] = args.as_slice() else {
        return Err(
            "usage: package_size_lab <node db> <secondary dir> <stokenet|mainnet> <listing>".into(),
        );
    };
    let network = match network.as_str() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => return Err(format!("unknown network {other}")),
    };
    let dec = AddressBech32Decoder::new(&network);
    let view = NodeDb::open_secondary(Path::new(db), Path::new(sec)).map_err(|e| e.to_string())?;
    let file = std::fs::File::open(listing).map_err(|e| e.to_string())?;
    let mut partitions: BTreeMap<u8, Sizes> = BTreeMap::new();
    let mut packages = 0u64;
    for line in std::io::BufReader::new(file).lines() {
        let line = line.map_err(|e| e.to_string())?;
        let Some(address) = line.split_whitespace().next() else {
            continue;
        };
        let (_, node) = dec
            .validate_and_decode(address)
            .map_err(|e| format!("{address}: {e:?}"))?;
        packages += 1;
        let prefix = node_prefix(&node);
        view.for_each_prefix(SUBSTATES, &prefix, |key, value| {
            let partition = key.get(prefix.len()).copied().unwrap_or(255);
            let entry = partitions.entry(partition).or_default();
            entry.substates += 1;
            entry.key_bytes += key.len() as u64;
            entry.value_bytes += value.len() as u64;
            entry.largest = entry.largest.max(value.len() as u64);
            Ok(())
        })
        .map_err(|e| format!("{e:?}"))?;
    }
    println!("packages {packages}");
    for (partition, s) in partitions {
        println!(
            "partition {partition}: {} substates, keys {} B, values {} B, largest value {} B",
            s.substates, s.key_bytes, s.value_bytes, s.largest
        );
    }
    Ok(())
}
