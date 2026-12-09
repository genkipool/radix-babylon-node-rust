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
