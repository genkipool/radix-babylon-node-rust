#![allow(clippy::unwrap_used, reason = "tests")]

use super::*;
use radix_transactions::model::RawNotarizedTransaction;
use serde_json::Value;

/// The last mainnet transaction whose classes the Gateway worked out with rules older than
/// today's. It keeps them: one manifest shape has fewer classes up to here than from 344752 on.
const LAST_BY_OLDER_RULES: u64 = 344_465;

/// How the classes of a Gateway's transaction differ from ours, when they do.
fn difference(network: &str, transaction: &Value) -> Option<String> {
    let raw = hex::decode(transaction["raw_hex"].as_str().unwrap()).unwrap();
    let parsed = RawNotarizedTransaction::from_vec(raw).into_typed().unwrap();
    let ours = manifest_classes(&parsed);
    let theirs = transaction["manifest_classes"].as_array().unwrap();
    let theirs: Vec<&str> = theirs.iter().map(|c| c.as_str().unwrap()).collect();
    let version = transaction["state_version"].as_u64().unwrap();
    let older = network == "mainnet" && version <= LAST_BY_OLDER_RULES && !theirs.is_empty();
    let same = ours == theirs || (older && theirs.iter().all(|class| ours.contains(class)));
    (!same).then(|| format!("{network} {version} {ours:?} {theirs:?}"))
}

/// Real transactions of every class, from the mainnet Gateway's `/stream/transactions`.
#[test]
fn mainnet_transactions_have_the_gateways_classes() {
    let path = radixd_testdata::mainnet_dir().join("../gateway-mainnet/manifest-classes.jsonl.zst");
    let lines = String::from_utf8(radixd_testdata::read(path).unwrap()).unwrap();
    let mut differ = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for line in lines.lines() {
        let transaction: Value = serde_json::from_str(line).unwrap();
        for class in transaction["manifest_classes"].as_array().unwrap() {
            seen.insert(class.as_str().unwrap().to_owned());
        }
        differ.extend(difference("mainnet", &transaction));
    }
    assert_eq!(seen.len(), CLASSES.len());
    assert!(differ.is_empty(), "{}\n{}", differ.len(), differ.join("\n"));
}

/// Every transaction in the recorded details (`RADIXD_RECORDINGS`) has the Gateway's classes.
#[test]
fn recorded_transactions_have_the_gateways_classes() {
    let mut differ = Vec::new();
    crate::support_tests::each_recorded(
        "transaction__committed-details.jsonl.gz",
        |network, _, line| {
            let transaction = &line["response"]["transaction"];
            differ.extend(difference(&network.logical_name, transaction));
        },
    );
    assert!(differ.is_empty(), "{}\n{}", differ.len(), differ.join("\n"));
}

#[path = "manifest_classes/built_tests.rs"]
mod built;
