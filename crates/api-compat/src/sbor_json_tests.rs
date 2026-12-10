#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use serde_json::json;

use super::programmatic_json;

#[derive(ScryptoSbor)]
struct IdentifierAuthBadge {
    created: i64,
    identifier_component_address: ComponentAddress,
}

#[test]
fn a_value_is_written_with_its_schema_s_type_and_field_names() {
    let (type_id, schema) =
        generate_full_schema_from_single_type::<IdentifierAuthBadge, ScryptoCustomSchema>();
    let component = ComponentAddress::new_or_panic([
        EntityType::GlobalGenericComponent as u8,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        16,
        17,
        18,
        19,
        20,
        21,
        22,
        23,
        24,
        25,
        26,
        27,
        28,
        29,
    ]);
    let payload = scrypto_encode(&IdentifierAuthBadge {
        created: 1_791_844_509,
        identifier_component_address: component,
    })
    .unwrap();
    let network = NetworkDefinition::stokenet();
    let encoder = AddressBech32Encoder::new(&network);
    let address = encoder.encode(component.as_bytes()).unwrap();
    assert_eq!(
        programmatic_json(&payload, &schema, type_id, &encoder),
        Some(json!({
            "kind": "Tuple",
            "type_name": "IdentifierAuthBadge",
            "fields": [
                {"kind": "I64", "field_name": "created", "value": "1791844509"},
                {"kind": "Reference", "type_name": "ComponentAddress",
                 "field_name": "identifier_component_address", "value": address}
            ]
        }))
    );
    // Not of that type, and not SBOR.
    assert_eq!(
        programmatic_json(&scrypto_encode(&7u8).unwrap(), &schema, type_id, &encoder),
        None
    );
    assert_eq!(programmatic_json(&[1, 2], &schema, type_id, &encoder), None);
}

#[derive(ScryptoSbor)]
struct Offer {
    wanted: Vec<Pair>,
    by_name: IndexMap<String, Vec<Pair>>,
}

#[derive(ScryptoSbor)]
struct Pair {
    n: u8,
}

#[test]
fn an_array_s_element_type_is_not_named_as_the_toolkit_writes_it() {
    let (type_id, schema) = generate_full_schema_from_single_type::<Offer, ScryptoCustomSchema>();
    let mut by_name = IndexMap::new();
    by_name.insert("a".to_string(), vec![Pair { n: 2 }]);
    let payload = scrypto_encode(&Offer {
        wanted: vec![Pair { n: 1 }],
        by_name,
    })
    .unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let json = programmatic_json(&payload, &schema, type_id, &enc).unwrap();
    let pair = json!({"kind": "Tuple", "type_name": "Pair", "fields": [
        {"kind": "U8", "field_name": "n", "value": "1"}]});
    assert_eq!(
        json["fields"][0],
        json!({"kind": "Array", "field_name": "wanted", "element_kind": "Tuple",
               "elements": [pair]})
    );
    // Nested in a map's value too; the map's own names stay.
    let entry = &json["fields"][1];
    assert_eq!(entry["value_kind"], "Array");
    assert_eq!(entry["entries"][0]["value"]["element_kind"], "Tuple");
    assert!(
        entry["entries"][0]["value"].get("element_name").is_none(),
        "{json}"
    );
}

mod key_json {
    use crate::shapes::{self, StateKeyValueStoreDataRequest};
    use crate::validation::Context;
    use serde_json::{Value, json};

    /// What the mainnet Gateway (1.10.7) found for a real key of each kind given as its own
    /// programmatic JSON and as variants of it, recorded with `keyjson_match_probe.py`.
    static FOUND: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        radixd_testdata::text("gateway-mainnet/key-json-found.jsonl").unwrap()
    });

    #[test]
    fn key_json_finds_what_the_gateway_finds() {
        let cx = Context {
            hrp_suffix: "rdx",
            now_ms: 1_796_000_000_000,
        };
        let mut different = Vec::new();
        for line in FOUND.lines() {
            let case: Value = serde_json::from_str(line).unwrap();
            let body = json!({"key_value_store_address": case["store"],
                              "keys": [{"key_json": case["key_json"]}]});
            let model =
                shapes::read::<StateKeyValueStoreDataRequest>(body.to_string().as_bytes(), &cx)
                    .unwrap();
            let encoded = super::super::encode_programmatic(&model["keys"][0]["key_json"]);
            let found = encoded.map(hex::encode).as_deref() == case["raw_hex"].as_str();
            if found != case["found"].as_bool().unwrap() {
                different.push(format!("{} {}", case["label"], case["key_json"]));
            }
        }
        assert_eq!(different, Vec::<String>::new());
        assert_eq!(FOUND.lines().count(), 99);
    }
}
