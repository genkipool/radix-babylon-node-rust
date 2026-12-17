#![allow(clippy::unwrap_used, clippy::print_stdout, reason = "test")]

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radix_engine_interface::object_modules::metadata::{
    MetadataValue, UncheckedOrigin, UncheckedUrl,
};
use serde_json::json;

use super::{instant_text, metadata_item_value};
use crate::support_tests::{gunzip_lines, walk};

fn stokenet() -> AddressBech32Encoder {
    AddressBech32Encoder::new(&NetworkDefinition::stokenet())
}

/// `value`'s `typed` JSON, and its whole item value's JSON.
fn typed_json(value: &MetadataValue) -> serde_json::Value {
    let raw = scrypto_encode(value).unwrap();
    let item = metadata_item_value(&raw, &stokenet()).unwrap();
    assert_eq!(item.raw_hex, hex::encode(&raw));
    serde_json::to_value(item.typed).unwrap()
}

#[test]
fn instants_are_written_to_the_second_and_clamped_as_the_gateway_does() {
    assert_eq!(instant_text(1_687_446_137), "2023-06-22T15:02:17Z");
    assert_eq!(instant_text(0), "1970-01-01T00:00:00Z");
    assert_eq!(instant_text(-1), "1969-12-31T23:59:59Z");
    assert_eq!(instant_text(-12_212_553_600), "1583-01-01T00:00:00Z");
    assert_eq!(instant_text(-12_212_553_601), "1583-01-01T00:00:00Z");
    assert_eq!(instant_text(i64::MIN), "1583-01-01T00:00:00Z");
    assert_eq!(instant_text(253_402_300_799), "9999-12-31T23:59:59Z");
    assert_eq!(instant_text(253_402_300_800), "9999-12-31T23:59:59Z");
    assert_eq!(instant_text(i64::MAX), "9999-12-31T23:59:59Z");
}

#[test]
fn scalar_values_take_the_gateway_s_typed_shapes() {
    let resource = ResourceAddress::new_or_panic(
        [EntityType::GlobalNonFungibleResourceManager as u8; NodeId::LENGTH],
    );
    let id = NonFungibleLocalId::integer(42);
    let cases = [
        (
            MetadataValue::String("a".into()),
            json!({"type": "String", "value": "a"}),
        ),
        (
            MetadataValue::Bool(true),
            json!({"type": "Bool", "value": true}),
        ),
        (MetadataValue::U8(7), json!({"type": "U8", "value": "7"})),
        (
            MetadataValue::U32(u32::MAX),
            json!({"type": "U32", "value": "4294967295"}),
        ),
        (
            MetadataValue::U64(u64::MAX),
            json!({"type": "U64", "value": "18446744073709551615"}),
        ),
        (
            MetadataValue::I32(-4),
            json!({"type": "I32", "value": "-4"}),
        ),
        (
            MetadataValue::I64(i64::MIN),
            json!({"type": "I64", "value": "-9223372036854775808"}),
        ),
        (
            MetadataValue::Decimal(Decimal::try_from("-2.1").unwrap()),
            json!({"type": "Decimal", "value": "-2.1"}),
        ),
        (
            MetadataValue::NonFungibleLocalId(id.clone()),
            json!({"type": "NonFungibleLocalId", "value": "#42#"}),
        ),
        (
            MetadataValue::Instant(Instant::new(-62_135_596_800)),
            json!({"type": "Instant", "value": "1583-01-01T00:00:00Z",
                   "unix_timestamp_seconds": "-62135596800"}),
        ),
        (
            MetadataValue::Url(UncheckedUrl("not a url".into())),
            json!({"type": "Url", "value": "not a url"}),
        ),
        (
            MetadataValue::Origin(UncheckedOrigin("o".into())),
            json!({"type": "Origin", "value": "o"}),
        ),
        (
            MetadataValue::PublicKey(PublicKey::Secp256k1(Secp256k1PublicKey([3; 33]))),
            json!({"type": "PublicKey", "value": {"key_type": "EcdsaSecp256k1",
                   "key_hex": "03".repeat(33)}}),
        ),
        (
            MetadataValue::PublicKeyHash(PublicKeyHash::Secp256k1(Secp256k1PublicKeyHash([4; 29]))),
            json!({"type": "PublicKeyHash", "value": {"key_hash_type": "EcdsaSecp256k1",
                   "hash_hex": "04".repeat(29)}}),
        ),
        (
            MetadataValue::NonFungibleGlobalId(NonFungibleGlobalId::new(resource, id)),
            json!({"type": "NonFungibleGlobalId",
                   "resource_address": stokenet().encode(resource.as_node_id().as_bytes()).unwrap(),
                   "non_fungible_id": "#42#"}),
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(typed_json(&value), expected, "{value:?}");
    }
}

#[test]
fn array_values_take_the_gateway_s_typed_shapes() {
    let cases = [
        (
            MetadataValue::U8Array(vec![]),
            json!({"type": "U8Array", "value_hex": ""}),
        ),
        (
            MetadataValue::BoolArray(vec![true, false]),
            json!({"type": "BoolArray", "values": [true, false]}),
        ),
        (
            MetadataValue::I64Array(vec![-1, 2]),
            json!({"type": "I64Array", "values": ["-1", "2"]}),
        ),
        (
            MetadataValue::InstantArray(vec![Instant::new(0), Instant::new(i64::MAX)]),
            json!({"type": "InstantArray",
                   "values": ["1970-01-01T00:00:00Z", "9999-12-31T23:59:59Z"],
                   "values_unix_timestamp_seconds": ["0", "9223372036854775807"]}),
        ),
        (
            MetadataValue::PublicKeyHashArray(vec![]),
            json!({"type": "PublicKeyHashArray", "values": []}),
        ),
        (
            MetadataValue::StringArray(vec!["x".into(), String::new()]),
            json!({"type": "StringArray", "values": ["x", ""]}),
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(typed_json(&value), expected, "{value:?}");
    }
}

#[test]
fn what_is_not_a_metadata_value_does_not_read() {
    let enc = stokenet();
    // Valid SBOR, but not a MetadataValue: a bare string, an unknown variant, trailing bytes.
    assert!(metadata_item_value(&scrypto_encode(&"a").unwrap(), &enc).is_none());
    let unknown = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 99,
        fields: vec![],
    })
    .unwrap();
    assert!(metadata_item_value(&unknown, &enc).is_none());
    let mut trailing = scrypto_encode(&MetadataValue::U8(1)).unwrap();
    trailing.push(0);
    assert!(metadata_item_value(&trailing, &enc).is_none());
    assert!(metadata_item_value(&[], &enc).is_none());
}

/// Up to three distinct values of each type the mainnet and Stokenet Gateways wrote in metadata
/// pages recorded on 5 December 2026 (`metadata-values.jsonl.zst`), every type among them, come
/// out the same: `raw_hex`, `programmatic_json` and `typed`.
#[test]
fn kept_values_of_every_type_come_out_the_same() {
    let kept = radixd_testdata::read(
        radixd_testdata::mainnet_dir().join("../gateway-mainnet/metadata-values.jsonl.zst"),
    )
    .unwrap();
    let mut types = std::collections::BTreeSet::new();
    for line in String::from_utf8(kept).unwrap().lines() {
        let record: serde_json::Value = serde_json::from_str(line).unwrap();
        let network = match record["network"].as_str() {
            Some("mainnet") => NetworkDefinition::mainnet(),
            _ => NetworkDefinition::stokenet(),
        };
        let want = &record["value"];
        let raw = hex::decode(want["raw_hex"].as_str().unwrap()).unwrap();
        let ours = metadata_item_value(&raw, &AddressBech32Encoder::new(&network))
            .map(|v| serde_json::to_value(v).unwrap());
        assert_eq!(ours.as_ref(), Some(want));
        types.insert(want["typed"]["type"].as_str().unwrap().to_owned());
    }
    // Every variant of `MetadataValue`: 16 scalars and their 16 arrays.
    assert_eq!(types.len(), 32, "{types:?}");
}

/// Every item value in the recorded metadata pages (`RADIXD_RECORDINGS`) comes out the same:
/// `raw_hex`, `programmatic_json` and `typed`.
#[test]
fn recorded_item_values_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let (mut checked, mut different) = (0, 0);
    for entry in walk(std::path::Path::new(&root)) {
        if !entry.ends_with("state__entity__page__metadata.jsonl.gz") {
            continue;
        }
        let network = if entry.to_string_lossy().contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        let enc = AddressBech32Encoder::new(&network);
        for line in gunzip_lines(&entry) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            for item in record["response"]["items"].as_array().unwrap() {
                let recorded = &item["value"];
                let raw = hex::decode(recorded["raw_hex"].as_str().unwrap()).unwrap();
                let ours =
                    metadata_item_value(&raw, &enc).map(|v| serde_json::to_value(v).unwrap());
                checked += 1;
                if ours.as_ref() != Some(recorded) {
                    different += 1;
                    println!("DIFFERENT {recorded} | {ours:?}");
                }
            }
        }
    }
    println!("recorded metadata values: {checked}, different: {different}");
    assert!(checked > 0, "no recorded value checked");
    assert_eq!(different, 0);
}
