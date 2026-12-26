use super::*;

#[test]
fn a_non_fungible_resource_s_data_entry_is_an_id_minted_and_maybe_burned() {
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let id = scrypto_encode(&NonFungibleLocalId::integer(6)).unwrap();
    let sort = [&hash(&id).0[..20], &id[..]].concat();
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let tombstone = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![unit(0), unit(1)],
        }],
    })
    .unwrap();
    let live = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![ScryptoValue::U8 { value: 1 }],
                },
                unit(0),
            ],
        }],
    })
    .unwrap();
    for (value, burned, payload) in [
        (live, false, Some(vec![0x5c, 0x07, 1])),
        (tombstone, true, None),
    ] {
        assert_eq!(
            vault_fact(&db_key(&badge, 65, &sort), &value),
            Ok(Some(VaultFact::Data(DataEntry {
                resource: badge,
                id: id.clone(),
                sort: sort.clone(),
                burned,
                payload,
            })))
        );
    }
    // Another partition of the resource gives nothing; a bad key is refused.
    assert_eq!(vault_fact(&db_key(&badge, 64, &sort), &[0x5c]), Ok(None));
    let mut wrong = sort;
    wrong[0] ^= 1;
    assert_eq!(
        vault_fact(&db_key(&badge, 65, &wrong), &[0x5c, 0x21, 0x00]),
        Err(SeedError::BadIdKey(badge))
    );
}

#[test]
fn schemas_blueprint_types_and_data_types_are_read_from_any_node_that_stores_them() {
    use radix_engine_interface::blueprints::package::{
        BlueprintDefinition, BlueprintInterface, BlueprintType, BlueprintVersionKey,
        IndexedStateSchema,
    };
    use radix_engine_interface::types::{BlueprintInfo, ObjectInfo, ObjectType, OuterObjectInfo};
    let package = node(EntityType::GlobalPackage, 4);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let account = node(EntityType::GlobalAccount, 6);
    let hash_key = scrypto_encode(&SchemaHash(Hash([3; 32]))).unwrap();
    let held = ScryptoValue::U8 { value: 9 };
    // A schema in any node's schema partition, under its hash.
    for owner in [package, badge, account] {
        assert_eq!(
            vault_fact(
                &db_key(&owner, 1, &map_sort(&hash_key)),
                &kv_entry(Some(held.clone()))
            ),
            Ok(Some(VaultFact::Schema(SchemaEntry {
                node: owner,
                hash: SchemaHash(Hash([3; 32])),
                sort: map_sort(&hash_key),
                schema: vec![0x5c, 0x07, 9],
            })))
        );
    }
    // An empty entry, or a key that is not a hash: nothing; a bad hash prefix: refused.
    assert_eq!(
        vault_fact(&db_key(&package, 1, &map_sort(&hash_key)), &kv_entry(None)),
        Ok(None)
    );
    let not_hash = [0x5c, 0x07, 1];
    assert_eq!(
        vault_fact(
            &db_key(&package, 1, &map_sort(&not_hash)),
            &kv_entry(Some(held.clone()))
        ),
        Ok(None)
    );
    let mut bad = map_sort(&hash_key);
    bad[0] ^= 1;
    assert_eq!(
        vault_fact(&db_key(&package, 1, &bad), &kv_entry(Some(held))),
        Err(SeedError::BadIdKey(package))
    );

    // A package's blueprint definition: its interface's types.
    let ticket = ScopedTypeId(SchemaHash(Hash([3; 32])), LocalTypeId::SchemaLocalIndex(2));
    let definition = BlueprintDefinition {
        interface: BlueprintInterface {
            blueprint_type: BlueprintType::Outer,
            is_transient: false,
            generics: vec![],
            feature_set: index_set_new(),
            state: IndexedStateSchema {
                fields: None,
                collections: vec![],
                num_logical_partitions: 0,
            },
            functions: index_map_new(),
            events: index_map_new(),
            types: [("Ticket".to_string(), ticket)].into_iter().collect(),
        },
        function_exports: index_map_new(),
        hook_exports: index_map_new(),
    };
    let versioned = ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![scrypto_decode(&scrypto_encode(&definition).unwrap()).unwrap()],
    };
    let shop = scrypto_encode(&BlueprintVersionKey::new_default("Shop")).unwrap();
    assert_eq!(
        vault_fact(
            &db_key(&package, 65, &map_sort(&shop)),
            &kv_entry(Some(versioned.clone()))
        ),
        Ok(Some(VaultFact::BlueprintTypes {
            package,
            blueprint: "Shop".to_string(),
            types: vec![("Ticket".to_string(), ticket)],
        }))
    );
    // Partition 65 of another kind of node is not a blueprint definition.
    assert_eq!(
        vault_fact(
            &db_key(&account, 65, &map_sort(&shop)),
            &kv_entry(Some(versioned))
        ),
        Ok(None)
    );

    // A non-fungible resource's TypeInfo: its data type.
    let data_type = GenericSubstitution::Local(ticket);
    let info = ObjectInfo {
        blueprint_info: BlueprintInfo {
            blueprint_id: BlueprintId::new(&RESOURCE_PACKAGE, "NonFungibleResourceManager"),
            blueprint_version: Default::default(),
            outer_obj_info: OuterObjectInfo::None,
            features: index_set_new(),
            generic_substitutions: vec![data_type.clone()],
        },
        object_type: ObjectType::Global {
            modules: index_map_new(),
        },
    };
    let type_info = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![scrypto_decode(&scrypto_encode(&info).unwrap()).unwrap()],
    })
    .unwrap();
    assert_eq!(
        vault_fact(&db_key(&badge, 0, &[0]), &type_info),
        Ok(Some(VaultFact::DataType {
            resource: badge,
            data_type,
        }))
    );
    // Another field of partition 0 gives nothing.
    assert_eq!(vault_fact(&db_key(&badge, 0, &[1]), &type_info), Ok(None));
}

#[test]
fn a_non_fungible_resource_s_main_field_zero_is_its_id_type() {
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let id_type_field = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 0,
                    fields: vec![unit(3)],
                },
                unit(1),
            ],
        }],
    })
    .unwrap();
    assert_eq!(
        vault_fact(&db_key(&badge, 64, &[0]), &id_type_field),
        Ok(Some(VaultFact::IdType {
            resource: badge,
            id_type: NonFungibleIdType::RUID,
        }))
    );
    assert_eq!(
        vault_fact(&db_key(&badge, 64, &[1]), &id_type_field),
        Ok(None)
    );
}
