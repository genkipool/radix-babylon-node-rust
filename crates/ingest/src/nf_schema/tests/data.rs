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
    // So is a data entry under a field key (simulated: the node keys data by id).
    let field = writing(vec![(
        nft,
        65,
        SubstateKey::Field(0),
        Create {
            new: vec![0x5c, 0x07, 1],
        },
    )]);
    assert!(nf_data_writes(&field).is_err());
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

/// Type fields that do not decode, or that a transaction deleted (simulated: the engine never
/// deletes them), give no type.
#[test]
fn type_fields_that_do_not_decode_or_are_deleted_give_nothing() {
    use SubstateChangeAction::{Create, Delete};
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 4);
    let kv = node(EntityType::InternalKeyValueStore, 5);
    for change in [Create { new: vec![1] }, Delete { previous: vec![1] }] {
        let r = writing(vec![
            (nft, 64, SubstateKey::Field(0), change.clone()),
            (nft, 0, SubstateKey::Field(0), change.clone()),
            (kv, 0, SubstateKey::Field(0), change),
        ]);
        assert_eq!(nf_id_type_writes(&r), vec![]);
        assert_eq!(kv_type_writes(&r), vec![]);
        assert_eq!(nf_data_type_writes(&r), vec![]);
    }
}

/// A resource, a store and a package written only outside the partitions these read (simulated:
/// in the corpus a written resource always writes its data too) give nothing.
#[test]
fn writes_outside_the_read_partitions_give_nothing() {
    use SubstateChangeAction::Create;
    let field = |n| (n, 0, SubstateKey::Field(0), Create { new: vec![1] });
    let r = writing(vec![
        field(node(EntityType::GlobalNonFungibleResourceManager, 6)),
        field(node(EntityType::InternalKeyValueStore, 7)),
        field(node(EntityType::GlobalPackage, 8)),
    ]);
    assert_eq!(kv_writes(&r), Ok(vec![]));
    assert_eq!(nf_data_writes(&r), Ok(vec![]));
    assert_eq!(blueprint_type_writes(&r), vec![]);
    assert_eq!(crate::minted_ids(&r), Ok(vec![]));
    assert_eq!(crate::burned_ids(&r), Ok(vec![]));
}
