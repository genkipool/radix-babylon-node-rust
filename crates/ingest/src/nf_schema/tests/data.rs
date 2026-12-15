use super::*;

#[test]
fn data_writes_are_creates_and_updates_of_a_non_fungible_resource_s_data() {
    use SubstateChangeAction::{Create, Delete, Update};
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let fungible = node(EntityType::GlobalFungibleResourceManager, 3);
    let id = |n: u64| scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap();
    let u8_entry = |v| entry(Some(ScryptoValue::U8 { value: v }));
    let r = writing(vec![
        (
            nft,
            65,
            SubstateKey::Map(id(1)),
            Create { new: u8_entry(1) },
        ),
        (
            nft,
            65,
            SubstateKey::Map(id(2)),
            Update {
                new: entry(None),
                previous: u8_entry(2),
            },
        ),
        (
            nft,
            65,
            SubstateKey::Map(id(3)),
            Delete {
                previous: u8_entry(3),
            },
        ),
        (nft, 64, SubstateKey::Field(0), Create { new: u8_entry(4) }),
        (
            fungible,
            65,
            SubstateKey::Map(id(5)),
            Create { new: u8_entry(5) },
        ),
    ]);
    assert_eq!(
        nf_data_writes(&r),
        Ok(vec![
            (nft, id(1), Some(vec![0x5c, 0x07, 1])),
            (nft, id(2), None)
        ])
    );
    // A value that is not an entry is refused.
    let bad = writing(vec![(
        nft,
        65,
        SubstateKey::Map(id(1)),
        Create { new: vec![1] },
    )]);
    assert!(nf_data_writes(&bad).is_err());
}

#[test]
fn schemas_and_data_types_are_read_from_their_writes() {
    use SubstateChangeAction::{Create, Delete};
    let (_, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    let schema_bytes = scrypto_encode(&schema).unwrap();
    let schema_value: ScryptoValue = scrypto_decode(&schema_bytes).unwrap();
    let hash = SchemaHash(Hash([3; 32]));
    let package = node(EntityType::GlobalPackage, 4);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let local = GenericSubstitution::Local(ScopedTypeId(hash, LocalTypeId::SchemaLocalIndex(0)));
    let r = writing(vec![
        (
            package,
            1,
            SubstateKey::Map(scrypto_encode(&hash).unwrap()),
            Create {
                new: entry(Some(schema_value.clone())),
            },
        ),
        // Removed, and a key that is not a hash: left out.
        (
            nft,
            1,
            SubstateKey::Map(scrypto_encode(&SchemaHash(Hash([4; 32]))).unwrap()),
            Delete {
                previous: entry(Some(schema_value)),
            },
        ),
        (
            nft,
            1,
            SubstateKey::Map(vec![0x5c, 0x07, 1]),
            Create { new: entry(None) },
        ),
        (
            nft,
            0,
            SubstateKey::Field(0),
            Create {
                new: object(vec![local.clone()]),
            },
        ),
        (
            package,
            0,
            SubstateKey::Field(0),
            Create {
                new: object(vec![local.clone()]),
            },
        ),
    ]);
    assert_eq!(schema_writes(&r), vec![(package, hash, schema_bytes)]);
    assert_eq!(nf_data_type_writes(&r), vec![(nft, local)]);
}
