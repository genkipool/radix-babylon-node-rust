use radix_common::crypto::hash;
use radixd_index_store::Table;

use super::*;

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut id = [n; NodeId::LENGTH];
    id[0] = kind as u8;
    NodeId(id)
}

/// A `substates` key as the node writes it.
fn db_key(node: &NodeId, partition: u8, sort: &[u8]) -> Vec<u8> {
    let prefix = &hash(node.as_bytes()).0[..20];
    [&[50u8][..], prefix, node.as_bytes(), &[partition], sort].concat()
}

#[derive(ScryptoSbor)]
enum BalanceField {
    V1(BalanceFieldV1),
}
#[derive(ScryptoSbor)]
struct BalanceFieldV1 {
    payload: VersionedBalance,
    lock_status: LockStatus,
}
#[derive(ScryptoSbor)]
enum VersionedBalance {
    V1(Decimal),
}
#[derive(ScryptoSbor)]
enum LockStatus {
    Unlocked,
}

fn balance(amount: Decimal) -> Vec<u8> {
    scrypto_encode(&BalanceField::V1(BalanceFieldV1 {
        payload: VersionedBalance::V1(amount),
        lock_status: LockStatus::Unlocked,
    }))
    .unwrap()
}

fn type_info_naming(resource: NodeId) -> Vec<u8> {
    scrypto_encode(&ScryptoValue::Tuple {
        fields: vec![ScryptoValue::Custom {
            value: ScryptoCustomValue::Reference(Reference(resource)),
        }],
    })
    .unwrap()
}

fn ancestry(parent: NodeId, partition: u8, root: NodeId) -> Vec<u8> {
    let record = AncestryRecordV1 {
        parent: SubstateReference(parent, PartitionNumber(partition), SubstateKey::Field(0)),
        root: SubstateReference(root, PartitionNumber(5), SubstateKey::Field(0)),
    };
    scrypto_encode(&VersionedAncestryRecord::from(record)).unwrap()
}

#[test]
fn a_substate_key_splits_into_node_partition_and_sort_key() {
    let vault = node(EntityType::InternalFungibleVault, 7);
    let key = db_key(&vault, 64, &[0]);
    assert_eq!(substate_key(&key), Ok((vault, 64, &[0u8][..])));
}

#[test]
fn a_key_with_a_wrong_prefix_or_length_is_refused() {
    let vault = node(EntityType::InternalFungibleVault, 7);
    let mut key = db_key(&vault, 64, &[0]);
    key[3] ^= 1;
    assert!(matches!(substate_key(&key), Err(SeedError::BadNodeKey(_))));
    let mut key = db_key(&vault, 64, &[0]);
    key[0] = 49;
    assert!(matches!(
        substate_key(&key),
        Err(SeedError::BadSubstateKey(_))
    ));
    assert!(matches!(
        substate_key(&key[..30]),
        Err(SeedError::BadSubstateKey(_))
    ));
    assert!(matches!(
        substate_key(&[]),
        Err(SeedError::BadSubstateKey(_))
    ));
}

#[test]
fn a_fungible_balance_becomes_its_attos() {
    let vault = node(EntityType::InternalFungibleVault, 7);
    let amount = Decimal::try_from("12.5").unwrap();
    assert_eq!(
        vault_fact(&db_key(&vault, 64, &[0]), &balance(amount)),
        Ok(Some(VaultFact::Balance {
            vault,
            attos: amount.attos().to_le_bytes()
        }))
    );
    assert_eq!(
        vault_fact(&db_key(&vault, 64, &[0]), b"junk"),
        Err(SeedError::Balance(vault))
    );
}

#[test]
fn a_vault_type_info_gives_its_resource_of_the_right_kind() {
    let fungible = node(EntityType::InternalFungibleVault, 7);
    let nf = node(EntityType::InternalNonFungibleVault, 8);
    let xrd = node(EntityType::GlobalFungibleResourceManager, 1);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    assert_eq!(
        vault_fact(&db_key(&fungible, 0, &[0]), &type_info_naming(xrd)),
        Ok(Some(VaultFact::Resource {
            vault: fungible,
            resource: xrd
        }))
    );
    assert_eq!(
        vault_fact(&db_key(&nf, 0, &[0]), &type_info_naming(badge)),
        Ok(Some(VaultFact::Resource {
            vault: nf,
            resource: badge
        }))
    );
    // A fungible vault naming a non-fungible resource names none of its kind.
    assert_eq!(
        vault_fact(&db_key(&fungible, 0, &[0]), &type_info_naming(badge)),
        Err(SeedError::TypeInfo(fungible))
    );
}

#[test]
fn other_nodes_partitions_and_fields_give_nothing() {
    let fungible = node(EntityType::InternalFungibleVault, 7);
    let nf = node(EntityType::InternalNonFungibleVault, 8);
    let account = node(EntityType::GlobalAccount, 3);
    let junk = b"never decoded";
    assert_eq!(vault_fact(&db_key(&account, 64, &[0]), junk), Ok(None));
    assert_eq!(vault_fact(&db_key(&nf, 64, &[1]), junk), Ok(None));
    assert_eq!(vault_fact(&db_key(&fungible, 64, &[1]), junk), Ok(None));
    assert_eq!(vault_fact(&db_key(&fungible, 65, &[0]), junk), Ok(None));
    assert_eq!(vault_fact(&db_key(&nf, 66, &[0]), junk), Ok(None));
}

#[test]
fn a_non_fungible_vault_gives_its_count_and_the_ids_it_holds() {
    let nf = node(EntityType::InternalNonFungibleVault, 8);
    assert_eq!(
        vault_fact(&db_key(&nf, 64, &[0]), &balance(Decimal::from(3))),
        Ok(Some(VaultFact::Balance {
            vault: nf,
            attos: Decimal::from(3).attos().to_le_bytes(),
        }))
    );
    let id = scrypto_encode(&NonFungibleLocalId::integer(6)).unwrap();
    let sort = [&hash(&id).0[..20], &id[..]].concat();
    assert_eq!(
        vault_fact(&db_key(&nf, 65, &sort), &[0x5c, 0x21, 0x00]),
        Ok(Some(VaultFact::Id {
            vault: nf,
            id: id.clone(),
            sort: sort.clone(),
        }))
    );
    let mut wrong = sort;
    wrong[0] ^= 1;
    assert_eq!(
        vault_fact(&db_key(&nf, 65, &wrong), &[0x5c, 0x21, 0x00]),
        Err(SeedError::BadIdKey(nf))
    );
    assert_eq!(
        vault_fact(&db_key(&nf, 65, &id[..3]), &[]),
        Err(SeedError::BadIdKey(nf))
    );
}

#[test]
fn an_ancestry_record_gives_the_parent_and_for_a_fungible_vault_its_owner_row() {
    let account = node(EntityType::GlobalAccount, 3);
    let store = node(EntityType::InternalKeyValueStore, 4);
    let vault = node(EntityType::InternalFungibleVault, 7);
    let xrd = node(EntityType::GlobalFungibleResourceManager, 1);
    assert_eq!(
        ancestry_rows(
            store.as_bytes(),
            &ancestry(account, 65, account),
            |_| None,
            |_| Ok(1)
        ),
        Ok(vec![(
            Table::Parent,
            store.as_bytes().to_vec(),
            [account.as_bytes(), &[65]].concat()
        )])
    );
    assert_eq!(
        ancestry_rows(
            vault.as_bytes(),
            &ancestry(store, 64, account),
            |v| (*v == vault).then_some(xrd),
            |v| if *v == vault { Ok(77) } else { Ok(0) }
        ),
        Ok(vec![
            (
                Table::Parent,
                vault.as_bytes().to_vec(),
                [store.as_bytes(), &[64]].concat()
            ),
            (
                Table::EntityVault,
                [account.as_bytes(), xrd.as_bytes(), vault.as_bytes()].concat(),
                [&77u64.to_be_bytes()[..], &u32::MAX.to_be_bytes()].concat()
            ),
        ])
    );
    // The record of a vault that no longer exists (no resource in the substates).
    assert_eq!(
        ancestry_rows(
            vault.as_bytes(),
            &ancestry(store, 64, account),
            |_| None,
            |_| Ok(1)
        ),
        Ok(Vec::new())
    );
}

#[test]
fn a_malformed_record_or_an_internal_root_is_refused() {
    let store = node(EntityType::InternalKeyValueStore, 4);
    let vault = node(EntityType::InternalFungibleVault, 7);
    assert!(matches!(
        ancestry_rows(
            vault.as_bytes(),
            &ancestry(store, 64, store),
            |_| None,
            |_| Ok(1)
        ),
        Err(SeedError::Ancestry(_))
    ));
    assert!(matches!(
        ancestry_rows(vault.as_bytes(), b"junk", |_| None, |_| Ok(1)),
        Err(SeedError::Ancestry(_))
    ));
    assert!(matches!(
        ancestry_rows(&vault.as_bytes()[..5], b"junk", |_| None, |_| Ok(1)),
        Err(SeedError::Ancestry(_))
    ));
}

#[test]
fn a_creation_version_that_cannot_be_read_stops_the_owner_row() {
    let account = node(EntityType::GlobalAccount, 3);
    let vault = node(EntityType::InternalFungibleVault, 7);
    let xrd = node(EntityType::GlobalFungibleResourceManager, 1);
    assert_eq!(
        ancestry_rows(
            vault.as_bytes(),
            &ancestry(account, 64, account),
            |_| Some(xrd),
            |_| Err(SeedError::Tree("no leaf".into()))
        ),
        Err(SeedError::Tree("no leaf".into()))
    );
}

#[test]
fn the_leaves_read_are_field_zero_of_type_info_and_of_the_balance() {
    let vault = node(EntityType::InternalFungibleVault, 7);
    let (key, partition, sort) = creation_leaf(&vault);
    assert_eq!(
        db_key(&vault, 0, &[0]),
        [&[50u8][..], &key, &[partition], &sort].concat()
    );
    let (key, partition, sort) = balance_leaf(&vault);
    assert_eq!(
        db_key(&vault, 64, &[0]),
        [&[50u8][..], &key, &[partition], &sort].concat()
    );
}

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

/// A key-value entry holding `value` (unlocked), or empty.
fn kv_entry(value: Option<ScryptoValue>) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = value.map_or(unit(0), |v| ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![v],
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(0)],
        }],
    })
    .unwrap()
}

fn map_sort(key: &[u8]) -> Vec<u8> {
    [&hash(key).0[..20], key].concat()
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
            Ok(Some(VaultFact::Schema {
                node: owner,
                hash: SchemaHash(Hash([3; 32])),
                schema: vec![0x5c, 0x07, 9],
            }))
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
