#![allow(clippy::unwrap_used, clippy::print_stdout, reason = "tests")]

use radix_common::network::NetworkDefinition;

use super::{OPEN_API_SCHEMA_VERSION, gateway_status, network_configuration};
use crate::model::LedgerState;
use crate::support_tests::{gunzip_lines, walk};

/// Where each key of `text` first appears in `raw`, which must be increasing.
fn keys_in_order(ours: &str, raw: &str, keys: &[&str]) {
    let at = |text: &str, key: &str| text.find(&format!("\"{key}\"")).unwrap();
    let mut sorted = keys.to_vec();
    sorted.sort_by_key(|k| at(raw, k));
    let mut ours_sorted = keys.to_vec();
    ours_sorted.sort_by_key(|k| at(ours, k));
    assert_eq!(ours_sorted, sorted);
}

/// Every recorded network-configuration answer, mainnet and Stokenet, comes out the same, in the
/// same key order.
#[test]
fn recorded_network_configurations_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let mut checked = 0;
    for file in walk(std::path::Path::new(&root)) {
        let name = file.to_string_lossy().into_owned();
        if !name.ends_with("status__network-configuration.jsonl.gz") {
            continue;
        }
        let network = if name.contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        for line in gunzip_lines(&file) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            let ours = network_configuration(&network).unwrap();
            let ours_text = serde_json::to_string(&ours).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&ours_text).unwrap(),
                record["response"]
            );
            let keys: Vec<&str> = ours
                .well_known_addresses
                .0
                .iter()
                .map(|(k, _)| *k)
                .collect();
            let raw = &line[line.find("\"response\"").unwrap()..];
            keys_in_order(&ours_text, raw, &keys);
            checked += 1;
        }
    }
    assert!(checked > 0, "no recorded network configuration");
    println!("recorded network configurations equal: {checked}");
}

#[test]
fn the_gateway_status_names_radixd_and_the_schema_it_answers_to() {
    let state = LedgerState {
        network: "stokenet".into(),
        state_version: 7,
        proposer_round_timestamp: "2026-12-09T00:00:00Z".into(),
        epoch: 1,
        round: 2,
    };
    let status = serde_json::to_value(gateway_status(state)).unwrap();
    assert_eq!(status["ledger_state"]["state_version"], 7);
    assert_eq!(
        status["release_info"]["open_api_schema_version"],
        OPEN_API_SCHEMA_VERSION
    );
    let version = status["release_info"]["release_version"].as_str().unwrap();
    assert!(version.starts_with("radixd-"), "{version}");
    // Recorded answers carry the same three release fields.
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    for file in walk(std::path::Path::new(&root)) {
        if file
            .to_string_lossy()
            .ends_with("status__gateway-status.jsonl.gz")
        {
            for line in gunzip_lines(&file) {
                let record: serde_json::Value = serde_json::from_str(&line).unwrap();
                let theirs = record["response"]["release_info"].as_object().unwrap();
                let ours = status["release_info"].as_object().unwrap();
                assert_eq!(
                    theirs.keys().collect::<Vec<_>>(),
                    ours.keys().collect::<Vec<_>>()
                );
                assert_eq!(theirs["open_api_schema_version"], OPEN_API_SCHEMA_VERSION);
            }
        }
    }
}
