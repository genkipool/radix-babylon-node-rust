#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use serde_json::json;

use super::package_details;
use crate::codes::tests::{package, store_with};
use crate::nf_data::DataError;

/// Eleven codes: the first ten, newest first, with the cursor to the last one and the first told
/// again beside them. An empty collection has no `total_count`.
#[test]
fn ten_of_each_collection_are_told_and_a_cursor_to_the_rest() {
    let p = package(1);
    let touches: Vec<_> = (1..=11u8).map(|n| (p, u64::from(n), 0, n, false)).collect();
    let (_dir, store) = store_with(&touches);
    let enc = AddressBech32Encoder::new(&NetworkDefinition::simulator());
    let details = package_details(&store.view(), &enc, &p, 11).unwrap();
    let codes = details["codes"]["items"].as_array().unwrap();
    let told: Vec<_> = codes.iter().map(|c| c["code_hex"].clone()).collect();
    let newest_ten: Vec<_> = (2..=11u8)
        .rev()
        .map(|n| json!(hex::encode([n, n])))
        .collect();
    assert_eq!(told, newest_ten);
    assert_eq!(details["codes"]["total_count"], 11);
    assert_eq!(details["codes"]["next_cursor"], "eyJvIjoxMH0=");
    for field in ["vm_type", "code_hash_hex", "code_hex"] {
        assert_eq!(details[field], codes[0][field], "{field}");
    }
    assert_eq!(details["blueprints"], json!({"items": []}));
    assert_eq!(details["schemas"], json!({"items": []}));

    // Ten at version 10: no cursor.
    let details = package_details(&store.view(), &enc, &p, 10).unwrap();
    assert_eq!(details["codes"]["total_count"], 10);
    assert_eq!(details["codes"].get("next_cursor"), None);
}

#[test]
fn a_package_with_no_code_is_malformed() {
    let (_dir, store) = store_with(&[(package(1), 1, 0, 1, false)]);
    let enc = AddressBech32Encoder::new(&NetworkDefinition::simulator());
    let told = package_details(&store.view(), &enc, &package(2), 1);
    assert!(matches!(told, Err(DataError::Malformed)), "{told:?}");
}
