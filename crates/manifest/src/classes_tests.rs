#![allow(clippy::unwrap_used, reason = "tests")]

use super::*;
use crate::test_support::difference;
use serde_json::Value;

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

#[path = "classes/built_tests.rs"]
mod built;
