#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::BlueprintVersion;
use radix_engine_interface::types::{BlueprintInfo, ObjectInfo, ObjectType, OuterObjectInfo};

use super::{TypeInfoSubstate, data_type, entry_value, schema_entry};

fn object(substitutions: Vec<GenericSubstitution>) -> Vec<u8> {
    scrypto_encode(&TypeInfoSubstate::Object(ObjectInfo {
        blueprint_info: BlueprintInfo {
            blueprint_id: BlueprintId::new(&RESOURCE_PACKAGE, "NonFungibleResourceManager"),
            blueprint_version: BlueprintVersion::default(),
            outer_obj_info: OuterObjectInfo::None,
            features: index_set_new(),
            generic_substitutions: substitutions,
        },
        object_type: ObjectType::Global {
            modules: index_map_new(),
        },
    }))
    .unwrap()
}

/// A key-value entry substate holding `value` (`None`: an empty entry).
fn entry(value: Option<ScryptoValue>) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = match value {
        Some(v) => ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![v],
        },
        None => unit(0),
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(0)],
        }],
    })
    .unwrap()
}

#[test]
fn the_data_type_is_the_first_generic_substitution_of_an_object() {
    let local = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([7; 32])),
        LocalTypeId::SchemaLocalIndex(3),
    ));
    let remote = GenericSubstitution::Remote(BlueprintTypeIdentifier {
        package_address: RESOURCE_PACKAGE,
        blueprint_name: "Badges".into(),
        type_name: "Badge".into(),
    });
    assert_eq!(
        data_type(&object(vec![local.clone(), remote.clone()])),
        Some(local)
    );
    assert_eq!(data_type(&object(vec![remote.clone()])), Some(remote));
    assert_eq!(data_type(&object(vec![])), None);
    // Not an object's TypeInfo, or not one at all.
    let store = scrypto_encode(&TypeInfoSubstate::KeyValueStore(ScryptoValue::Bool {
        value: true,
    }))
    .unwrap();
    assert_eq!(data_type(&store), None);
    assert_eq!(data_type(&[0x5c, 0x21, 0x00]), None);
}

#[derive(ScryptoSbor)]
struct Badge {
    level: u8,
}

#[test]
fn a_schema_entry_gives_its_schema_and_an_empty_one_nothing() {
    let (local, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    let value: ScryptoValue = scrypto_decode(&scrypto_encode(&schema).unwrap()).unwrap();
    assert_eq!(schema_entry(&entry(Some(value))), Some(schema));
    assert!(matches!(local, LocalTypeId::SchemaLocalIndex(_)));
    assert_eq!(schema_entry(&entry(None)), None);
    // A value that is not a schema, and bytes that are not an entry.
    assert_eq!(
        schema_entry(&entry(Some(ScryptoValue::U8 { value: 1 }))),
        None
    );
    assert_eq!(entry_value(&[0x5c, 0x21, 0x00]), None);
    assert_eq!(
        entry_value(&entry(Some(ScryptoValue::U8 { value: 9 }))),
        Some(vec![0x5c, 0x07, 9])
    );
}
