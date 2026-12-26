#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::BTreeMap;

use radix_common::address::AddressBech32Decoder;
use radix_transactions::model::RawNotarizedTransaction;
use serde_json::Value;

use super::*;

/// The uses of the successful transactions among the recorded ones, by version.
fn uses_by_version(lines: &[Value]) -> BTreeMap<u64, ManifestUses> {
    lines
        .iter()
        .filter(|line| line["success"] == true)
        .map(|line| {
            let raw = hex::decode(line["raw_hex"].as_str().unwrap()).unwrap();
            let typed = RawNotarizedTransaction::from_vec(raw).into_typed().unwrap();
            let version = line["state_version"].as_u64().unwrap();
            (version, manifest_uses(&typed).unwrap())
        })
        .collect()
}

fn using<'a>(uses: &'a ManifestUses, kind: &str) -> &'a BTreeSet<NodeId> {
    match kind {
        "withdrawn_from" => &uses.withdrawn_from,
        "deposited_into" => &uses.deposited_into,
        "badges" => &uses.badges,
        "resources" => &uses.resources,
        _ => &uses.owner_calls,
    }
}

/// Each list is the first page of a filter of the mainnet Gateway's `/stream/transactions`: in
/// the stretch it covers, the recorded transactions with that use are the ones it has, no more
/// and no fewer.
#[test]
fn mainnet_transactions_use_what_the_gateway_says() {
    let path = radixd_testdata::mainnet_dir().join("../gateway-mainnet/manifest-uses.jsonl.zst");
    let text = String::from_utf8(radixd_testdata::read(path).unwrap()).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let uses = uses_by_version(&lines);
    let decoder = AddressBech32Decoder::new(&NetworkDefinition::mainnet());
    let mut checked = BTreeMap::new();
    let mut differ = Vec::new();
    for list in lines.iter().filter(|line| line["use"].is_string()) {
        let kind = list["use"].as_str().unwrap();
        let address = list["address"].as_str().unwrap();
        let (_, bytes) = decoder.validate_and_decode(address).unwrap();
        let id = NodeId(bytes.try_into().unwrap());
        let versions = list["versions"].as_array().unwrap();
        let listed: BTreeSet<u64> = versions.iter().map(|v| v.as_u64().unwrap()).collect();
        let last = versions.last().map_or(0, |v| v.as_u64().unwrap());
        for (version, uses) in &uses {
            let covered = list["whole"] == true
                || if list["order"] == "Asc" {
                    *version <= last
                } else {
                    *version >= last
                };
            let (ours, theirs) = (using(uses, kind).contains(&id), listed.contains(version));
            // The list of those without the owner's calls has only what affected the account.
            let same = if kind == "no_owner_calls" {
                !(ours && theirs)
            } else {
                !covered || ours == theirs
            };
            if theirs {
                *checked.entry(kind).or_insert(0) += 1;
            }
            if !same {
                differ.push(format!("{kind} {address} {version}: ours {ours}"));
            }
        }
    }
    assert!(differ.is_empty(), "{}\n{}", differ.len(), differ.join("\n"));
    assert!(
        checked.len() == 6 && checked.values().all(|n| *n > 60),
        "{checked:?}"
    );
}

#[path = "uses/built_tests.rs"]
mod built;
