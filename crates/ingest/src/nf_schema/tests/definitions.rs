use super::*;

#[test]
fn a_blueprint_definition_names_its_types() {
    use SubstateChangeAction::{Create, Delete};
    use radix_engine_interface::blueprints::package::BlueprintVersionKey;
    let a = ScopedTypeId(SchemaHash(Hash([1; 32])), LocalTypeId::SchemaLocalIndex(4));
    let b = ScopedTypeId(SchemaHash(Hash([2; 32])), LocalTypeId::SchemaLocalIndex(7));
    let entry_bytes = definition(&[("Badge", a), ("Ticket", b)]);
    assert_eq!(blueprint_type(&entry_bytes, "Ticket"), Some(b));
    assert_eq!(blueprint_type(&entry_bytes, "Other"), None);
    assert_eq!(
        blueprint_types(&entry_bytes),
        vec![("Badge".to_string(), a), ("Ticket".to_string(), b)]
    );
    // Not versioned V1, or not an entry: nothing.
    assert_eq!(blueprint_types(&entry(None)), vec![]);
    assert_eq!(blueprint_type(&[1, 2], "Badge"), None);

    let package = node(EntityType::GlobalPackage, 4);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let key = |name: &str| {
        SubstateKey::Map(scrypto_encode(&BlueprintVersionKey::new_default(name)).unwrap())
    };
    let r = writing(vec![
        (
            package,
            65,
            key("Shop"),
            Create {
                new: entry_bytes.clone(),
            },
        ),
        (
            package,
            65,
            key("Gone"),
            Delete {
                previous: entry_bytes.clone(),
            },
        ),
        (
            package,
            65,
            SubstateKey::Map(vec![0x5c, 0x07, 1]),
            Create {
                new: entry_bytes.clone(),
            },
        ),
        (
            nft,
            65,
            key("NotAPackage"),
            Create {
                new: entry_bytes.clone(),
            },
        ),
        (
            package,
            64,
            key("OtherPartition"),
            Create { new: entry_bytes },
        ),
    ]);
    assert_eq!(
        blueprint_type_writes(&r),
        vec![
            (package, "Shop".to_string(), "Badge".to_string(), a),
            (package, "Shop".to_string(), "Ticket".to_string(), b)
        ]
    );
}

#[test]
fn a_resource_s_id_type_is_its_main_field_zero() {
    use SubstateChangeAction::Create;
    for (d, kind) in [
        (0, NonFungibleIdType::String),
        (1, NonFungibleIdType::Integer),
        (2, NonFungibleIdType::Bytes),
        (3, NonFungibleIdType::RUID),
    ] {
        assert_eq!(id_type(&id_type_field(d)), Some(kind));
    }
    assert_eq!(id_type(&id_type_field(4)), None);
    assert_eq!(id_type(&entry(None)), None);
    assert_eq!(id_type(&[1, 2]), None);
    // An id type with fields is not one.
    let with_fields = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![ScryptoValue::U8 { value: 1 }],
                }],
            }],
        }],
    })
    .unwrap();
    assert_eq!(id_type(&with_fields), None);

    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let fungible = node(EntityType::GlobalFungibleResourceManager, 3);
    let r = writing(vec![
        (
            nft,
            64,
            SubstateKey::Field(1),
            Create {
                new: id_type_field(1),
            },
        ),
        (
            nft,
            64,
            SubstateKey::Field(0),
            Create {
                new: id_type_field(3),
            },
        ),
        (
            nft,
            0,
            SubstateKey::Field(0),
            Create {
                new: id_type_field(2),
            },
        ),
        (
            fungible,
            64,
            SubstateKey::Field(0),
            Create {
                new: id_type_field(1),
            },
        ),
    ]);
    assert_eq!(nf_id_type_writes(&r), vec![(nft, NonFungibleIdType::RUID)]);
}
