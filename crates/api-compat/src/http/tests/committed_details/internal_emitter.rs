//! An event of a component the index has no `TypeInfo` of.

use radix_common::data::scrypto::{ScryptoEncode, ScryptoValue, scrypto_encode};
use radix_common::prelude::{LocalTypeId, SchemaHash, ScopedTypeId, index_map_new, index_set_new};
use radix_engine_interface::blueprints::package::{
    BlueprintDefinition, BlueprintInterface, BlueprintPayloadDef, BlueprintType,
    BlueprintVersionKey, IndexedStateSchema,
};
use radixd_index_store::{package_touch_key, substate_key};

use super::*;

/// The definition of a blueprint whose only content is `events`.
fn definition(events: &[(&str, ScopedTypeId)]) -> BlueprintDefinition {
    let events = events
        .iter()
        .map(|(name, kind)| ((*name).to_owned(), BlueprintPayloadDef::Static(*kind)))
        .collect();
    BlueprintDefinition {
        interface: BlueprintInterface {
            blueprint_type: BlueprintType::Outer,
            is_transient: false,
            generics: Vec::new(),
            feature_set: index_set_new(),
            state: IndexedStateSchema {
                fields: None,
                collections: Vec::new(),
                num_logical_partitions: 0,
            },
            functions: index_map_new(),
            events,
            types: index_map_new(),
        },
        function_exports: index_map_new(),
        hook_exports: index_map_new(),
    }
}

/// `V1 { value: Some(V1(value)), lock_status: Unlocked }`.
fn entry(value: &impl ScryptoEncode) -> Vec<u8> {
    let enumeration = |discriminator, fields| ScryptoValue::Enum {
        discriminator,
        fields,
    };
    let value =
        radix_common::data::scrypto::scrypto_decode(&scrypto_encode(value).unwrap()).unwrap();
    let some = enumeration(1, vec![enumeration(0, vec![value])]);
    let whole = enumeration(
        0,
        vec![ScryptoValue::Tuple {
            fields: vec![some, enumeration(0, Vec::new())],
        }],
    );
    scrypto_encode(&whole).unwrap()
}

/// A component inside another (the index keeps no `TypeInfo` of it) that emits an event: its
/// blueprint is the one of the event's package that has that event with that type. No such
/// transaction was found in 750 000 mainnet versions, so the index's row is taken away here.
#[tokio::test]
async fn an_internal_components_blueprint_is_the_one_with_its_event() {
    let mut recorded = recorded();
    let case = recorded
        .cases
        .iter()
        .find(|case| version_of(case) == 93_880_398)
        .unwrap()
        .clone();
    let events = &case["gateway"]["receipt"]["detailed_events"];
    let of_pools: Vec<&Value> = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["identifier"]["blueprint"] == "TwoResourcePool")
        .collect();
    let event = of_pools[0];
    let decoder = radix_common::address::AddressBech32Decoder::new(&NetworkDefinition::mainnet());
    let bytes = |address: &Value| {
        let address = address.as_str().unwrap();
        decoder.validate_and_decode(address).unwrap().1
    };
    let pool = bytes(&event["emitter"]["method_emitter"]["entity"]);
    let package = bytes(&event["identifier"]["package"]);
    let before = recorded.rows.len();
    recorded
        .rows
        .retain(|(table, key, _)| *table != Table::Substate || !key.starts_with(&pool));
    assert!(recorded.rows.len() < before);

    let typed = |event: &Value| {
        let kind = &event["payload_type_definition"];
        let hash = hex::decode(kind["schema_hash_hex"].as_str().unwrap()).unwrap();
        let hash = SchemaHash(Hash(hash.try_into().unwrap()));
        let index = usize::try_from(kind["local_type_id"].as_u64().unwrap()).unwrap();
        (hash, index)
    };
    let right = |event: &Value| {
        let (hash, index) = typed(event);
        ScopedTypeId(hash, LocalTypeId::SchemaLocalIndex(index))
    };
    let (hash, index) = typed(event);
    let other_type = ScopedTypeId(hash, LocalTypeId::SchemaLocalIndex(index + 1));
    let other_schema = ScopedTypeId(
        SchemaHash(Hash([1; 32])),
        LocalTypeId::SchemaLocalIndex(index),
    );
    let name = event["identifier"]["event"].as_str().unwrap();
    let rows = &mut recorded.rows;
    let all: Vec<(&str, ScopedTypeId)> = of_pools
        .iter()
        .map(|event| (event["identifier"]["event"].as_str().unwrap(), right(event)))
        .collect();
    for (place, (blueprint, events)) in [
        ("OtherEvent", vec![("Else", right(event))]),
        ("Inner", all),
        ("OtherType", vec![(name, other_type)]),
        ("OtherSchema", vec![(name, other_schema)]),
    ]
    .into_iter()
    .enumerate()
    {
        let key = scrypto_encode(&BlueprintVersionKey::new_default(blueprint)).unwrap();
        rows.push((
            Table::PackageBlueprintTouch,
            package_touch_key(&package, 5, u32::try_from(place).unwrap()),
            key.clone(),
        ));
        rows.push((
            Table::Substate,
            substate_key(&package, 65, &key, 5),
            entry(&definition(&events)),
        ));
    }
    let api = api_at(LATE, rows, &answers(&case));
    let (status, answer) = api.post(ROUTE, case["request"].to_string()).await;
    assert_eq!(status, 200, "{answer}");
    let mut want = events.clone();
    for event in want.as_array_mut().unwrap() {
        if event["emitter"]["method_emitter"] == of_pools[0]["emitter"]["method_emitter"] {
            event["identifier"]["blueprint"] = json!("Inner");
        }
    }
    let told = &answer["transaction"]["receipt"]["detailed_events"];
    assert_eq!(*told, given(&want));
}
