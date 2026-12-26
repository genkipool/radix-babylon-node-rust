//! `/extensions/resource-holders/page` the whole way: genesis' own receipts, indexed, answer who
//! held what, as the mainnet Gateway tells each holder's balances at the end of genesis.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use super::*;

const PAGE: &str = "/extensions/resource-holders/page";

/// The 4 220 balances of the 3 779 holders, as `/state/entity/details` gives them at version 9
/// (`genesis-holders.jsonl.zst`), in pages of 90: each holder once, the largest amount first.
#[test]
fn genesis_holders_are_those_the_mainnet_gateway_tells() {
    let path = radixd_testdata::mainnet_dir().join("../gateway-mainnet/genesis-holders.jsonl.zst");
    let recorded = String::from_utf8(radixd_testdata::read(path).unwrap()).unwrap();
    let mut held: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for line in recorded.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let resource = row["resource"].as_str().unwrap().to_owned();
        let told = json!([row["holder"], row["amount"], row["last_updated"]]);
        assert!(held.entry(resource).or_default().insert(told.to_string()));
    }
    let balances: usize = held.values().map(BTreeSet::len).sum();
    assert_eq!((held.len(), balances), (14, 4220));
    let dir = tempfile::tempdir().unwrap();
    let store = genesis_index(dir.path());
    with_mainnet_server(store, move |base| {
        for (resource, holders) in &held {
            let mut request = json!({"resource_address": resource, "limit_per_page": 90});
            let mut told = BTreeSet::new();
            let mut last = None;
            for _ in 0..holders.len().div_ceil(90) {
                let (status, answer) = post_to(base, PAGE, &request);
                assert_eq!(status, 200, "{request}: {answer}");
                assert_eq!(answer["total_count"], holders.len(), "{resource}");
                for item in answer["items"].as_array().unwrap() {
                    let amount = match item["non_fungible_ids_count"].as_u64() {
                        Some(count) => count.to_string(),
                        None => item["amount"].as_str().unwrap().to_owned(),
                    };
                    let size = radix_common::math::Decimal::try_from(amount.as_str()).unwrap();
                    assert!(last.is_none_or(|last| size <= last), "{request}: {item}");
                    last = Some(size);
                    let updated = &item["last_updated_at_state_version"];
                    let row = json!([item["holder_address"], amount, updated]).to_string();
                    assert!(told.insert(row), "{request}: {item} again");
                }
                request["cursor"] = answer["next_cursor"].clone();
            }
            assert_eq!(request["cursor"], Value::Null, "{resource}");
            assert_eq!(&told, holders, "{resource}");
        }
    });
}
