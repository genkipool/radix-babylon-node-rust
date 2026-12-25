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

/// Every kind sbor writes, also those no mainnet value had (`I8`, `I16`, `I128`, `U128`, an
/// array that is not of bytes, every element kind): sbor's own programmatic JSON of a value
/// (the toolkit's writer) encodes back to the value's bytes; addresses of two networks do not.
#[test]
fn every_kind_encodes_back_to_its_bytes() {
    let r = |n: u8| Reference(NodeId([n; 30]));
    let kinds: Vec<ScryptoValue> = vec![
        ScryptoValue::Bool { value: true },
        ScryptoValue::I8 { value: -8 },
        ScryptoValue::I16 { value: -16 },
        ScryptoValue::I32 { value: -32 },
        ScryptoValue::I64 { value: -64 },
        ScryptoValue::I128 { value: -128 },
        ScryptoValue::U8 { value: 8 },
        ScryptoValue::U16 { value: 16 },
        ScryptoValue::U32 { value: 32 },
        ScryptoValue::U64 { value: 64 },
        ScryptoValue::U128 { value: 128 },
        ScryptoValue::String { value: "s".into() },
        ScryptoValue::Enum {
            discriminator: 3,
            fields: vec![],
        },
        ScryptoValue::Tuple { fields: vec![] },
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Reference(
                r(EntityType::GlobalFungibleResourceManager as u8),
            ),
        },
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Own(Own(NodeId(
                [EntityType::InternalFungibleVault as u8; 30],
            ))),
        },
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Decimal(Decimal::ONE),
        },
        ScryptoValue::Custom {
            value: ScryptoCustomValue::PreciseDecimal(PreciseDecimal::ONE),
        },
        ScryptoValue::Custom {
            value: ScryptoCustomValue::NonFungibleLocalId(NonFungibleLocalId::integer(7)),
        },
    ];
    let mut values: Vec<ScryptoValue> = kinds
        .iter()
        .map(|v| ScryptoValue::Array {
            element_value_kind: ValueKind::from_u8(scrypto_encode(v).unwrap()[1]).unwrap(),
            elements: vec![v.clone()],
        })
        .collect();
    values.extend(kinds);
    values.push(ScryptoValue::Array {
        element_value_kind: ValueKind::Array,
        elements: vec![ScryptoValue::Array {
            element_value_kind: ValueKind::U8,
            elements: vec![],
        }],
    });
    values.push(ScryptoValue::Map {
        key_value_kind: ValueKind::Map,
        value_value_kind: ValueKind::Tuple,
        entries: vec![],
    });
    for network in [
        NetworkDefinition::mainnet(),
        NetworkDefinition::stokenet(),
        NetworkDefinition::simulator(),
        NetworkDefinition::localnet(),
        NetworkDefinition::adapanet(),
    ] {
        let enc = AddressBech32Encoder::new(&network);
        for value in &values {
            let bytes = scrypto_encode(value).unwrap();
            let json = super::programmatic_json_schemaless(&bytes, &enc).unwrap();
            assert_eq!(
                super::encode_programmatic(&json).map(hex::encode),
                Some(hex::encode(&bytes)),
                "{json}"
            );
        }
    }
    // One value naming addresses of two networks; and kinds or texts sbor does not have.
    let two = ScryptoValue::Tuple {
        fields: vec![
            ScryptoValue::Custom {
                value: ScryptoCustomValue::Reference(r(
                    EntityType::GlobalFungibleResourceManager as u8
                )),
            },
            ScryptoValue::Custom {
                value: ScryptoCustomValue::Reference(r(
                    EntityType::GlobalFungibleResourceManager as u8
                )),
            },
        ],
    };
    let bytes = scrypto_encode(&two).unwrap();
    let mut json = super::programmatic_json_schemaless(
        &bytes,
        &AddressBech32Encoder::new(&NetworkDefinition::mainnet()),
    )
    .unwrap();
    let other = super::programmatic_json_schemaless(
        &bytes,
        &AddressBech32Encoder::new(&NetworkDefinition::stokenet()),
    )
    .unwrap();
    json["fields"][1] = other["fields"][1].clone();
    assert_eq!(super::encode_programmatic(&json), None);
    for odd in [
        json!({"kind": "U8", "value": "256"}),
        json!({"kind": "Bytes", "element_kind": "U8", "hex": "zz"}),
        json!({"kind": "Array", "element_kind": "Bytes", "elements": []}),
        json!({"kind": "Enum", "variant_id": 256, "fields": []}),
        json!({"kind": "Enum", "variant_id": [], "fields": []}),
        json!({"kind": "Enum", "variant_id": "1", "fields": []}),
        json!({"kind": "Reference", "value": "account_tdx_3g_1xyz"}),
        json!({"kind": "Reference", "value": "nohrp"}),
        json!({"kind": "Float", "value": "1"}),
    ] {
        let encoded = super::encode_programmatic(&odd);
        assert_eq!(encoded.is_some(), odd["variant_id"] == "1", "{odd}");
    }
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

    /// Real values with the programmatic JSON and bytes the mainnet Gateway wrote for them (keys
    /// and values of key-value stores, non-fungible data; `sbor_roundtrip_probe.py`): given back
    /// as a `key_json`, each encodes to its own bytes, as the toolkit's does.
    #[test]
    fn the_gateway_s_own_programmatic_json_encodes_back_to_its_bytes() {
        let cx = Context {
            hrp_suffix: "rdx",
            now_ms: 1_796_000_000_000,
        };
        let lines = radixd_testdata::read(
            radixd_testdata::mainnet_dir().join("../gateway-mainnet/sbor-roundtrip.jsonl.zst"),
        )
        .unwrap();
        let lines = String::from_utf8(lines).unwrap();
        let mut kinds = std::collections::BTreeSet::new();
        let mut different = Vec::new();
        for line in lines.lines() {
            let case: Value = serde_json::from_str(line).unwrap();
            for k in case["kinds"].as_array().unwrap() {
                kinds.insert(k.as_str().unwrap().to_owned());
            }
            let body = json!({"key_value_store_address":
                    "internal_keyvaluestore_rdx1kp03p4rh9z00d79qlk7pq68pwerhf9fqdju4xww6m00zp6pvpvlt6g",
                "keys": [{"key_json": case["programmatic_json"]}]});
            let model =
                shapes::read::<StateKeyValueStoreDataRequest>(body.to_string().as_bytes(), &cx)
                    .unwrap();
            let encoded = super::super::encode_programmatic(&model["keys"][0]["key_json"]);
            if encoded.map(hex::encode).as_deref() != case["raw_hex"].as_str() {
                different.push(case["raw_hex"].to_string());
            }
        }
        assert_eq!(different, Vec::<String>::new());
        assert_eq!(lines.lines().count(), 317);
        assert_eq!(kinds.len(), 17, "{kinds:?}");
    }
}
