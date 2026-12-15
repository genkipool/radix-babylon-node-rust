#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::network::NetworkDefinition;
use radix_common::prelude::{
    BlueprintId, Own, PackageAddress, Reference, ScryptoCustomValueKind, ScryptoEncode, ValueKind,
    index_map_new, index_set_new,
};
use radix_engine_interface::blueprints::package::{BlueprintVersion, StaticRoleDefinition};
use radix_engine_interface::blueprints::resource::{OwnerRoleUpdater, RoleKey, RoleList};
use radix_engine_interface::types::{BlueprintInfo, OuterObjectInfo};

use super::*;

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; 30];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

fn value_of(v: &impl ScryptoEncode) -> ScryptoValue {
    scrypto_decode(&scrypto_encode(v).unwrap()).unwrap()
}

fn unlocked() -> ScryptoValue {
    ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![],
    }
}

/// A field substate as the node stores it: `V1 { payload: V1(value), lock }`.
fn field_row(v: &impl ScryptoEncode) -> Vec<u8> {
    let payload = ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![value_of(v)],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![payload, unlocked()],
        }],
    })
    .unwrap()
}

/// A key-value entry as the node stores it: `V1 { value: Some(V1(value)), lock }`.
fn entry_row(v: &impl ScryptoEncode) -> Vec<u8> {
    let some = ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![value_of(v)],
        }],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![some, unlocked()],
        }],
    })
    .unwrap()
}

fn type_info_row(package: PackageAddress, blueprint: &str) -> Vec<u8> {
    let mut modules = index_map_new();
    modules.insert(AttachedModuleId::Metadata, BlueprintVersion::default());
    modules.insert(
        AttachedModuleId::RoleAssignment,
        BlueprintVersion::default(),
    );
    let info = ObjectInfo {
        blueprint_info: BlueprintInfo {
            blueprint_id: BlueprintId::new(&package, blueprint),
            blueprint_version: BlueprintVersion::default(),
            outer_obj_info: OuterObjectInfo::None,
            features: index_set_new(),
            generic_substitutions: vec![],
        },
        object_type: ObjectType::Global { modules },
    };
    // `TypeInfoSubstate::Object(info)`.
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![value_of(&info)],
    })
    .unwrap()
}

fn row(
    node: &NodeId,
    partition: u8,
    key: &[u8],
    version: u64,
    value: Vec<u8>,
) -> (Table, Vec<u8>, Vec<u8>) {
    (
        Table::Substate,
        substate_key(node.as_bytes(), partition, key, version),
        value,
    )
}

fn role_key(module: ModuleId, name: &str) -> Vec<u8> {
    scrypto_encode(&ModuleRoleKey::new(module, name)).unwrap()
}

#[test]
fn substates_are_read_as_they_stood_at_a_version() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let c = node(EntityType::GlobalGenericComponent, 1);
    let other = node(EntityType::GlobalGenericComponent, 2);
    let k = |n: u8| scrypto_encode(&format!("k{n}")).unwrap();
    store
        .seed(&[
            row(&c, 64, &[0], 5, vec![1]),
            row(&c, 64, &[0], 9, vec![2]),
            row(&c, 64, &[1], 7, vec![3]),
            row(&c, 64, &[1], 8, vec![]),
            row(&c, 6, &k(1), 3, vec![4]),
            row(&c, 6, &k(1), 6, vec![5]),
            row(&c, 6, &k(2), 4, vec![6]),
            row(&c, 6, &k(2), 5, vec![]),
            row(&c, 6, &k(3), 8, vec![7]),
            row(&other, 6, &k(1), 1, vec![8]),
        ])
        .unwrap();
    assert_eq!(substate_at(&store, &c, 64, &[0], 4).unwrap(), None);
    assert_eq!(substate_at(&store, &c, 64, &[0], 5).unwrap(), Some(vec![1]));
    assert_eq!(
        substate_at(&store, &c, 64, &[0], 20).unwrap(),
        Some(vec![2])
    );
    assert_eq!(substate_at(&store, &c, 64, &[1], 7).unwrap(), Some(vec![3]));
    // Deleted at 8.
    assert_eq!(substate_at(&store, &c, 64, &[1], 8).unwrap(), None);
    // Another key's row is not this one's.
    assert_eq!(substate_at(&store, &c, 64, &[2], 20).unwrap(), None);
    assert_eq!(
        map_at(&store, &c, 6, 4).unwrap(),
        [(k(1), vec![4]), (k(2), vec![6])]
    );
    assert_eq!(map_at(&store, &c, 6, 7).unwrap(), [(k(1), vec![5])]);
    assert_eq!(
        map_at(&store, &c, 6, 9).unwrap(),
        [(k(1), vec![5]), (k(3), vec![7])]
    );
}

#[test]
fn roles_come_in_the_gateway_s_order_each_with_its_rule_then() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let package = node(EntityType::GlobalPackage, 3);
    let package_address = PackageAddress::new_or_panic(package.0);
    let c = node(EntityType::GlobalGenericComponent, 1);
    // The template's order: minter, minter_updater, burner.
    let mut roles = index_map_new();
    for (name, updater) in [
        ("minter", "minter_updater"),
        ("minter_updater", "minter_updater"),
        ("burner", "burner"),
    ] {
        roles.insert(
            RoleKey::new(name),
            RoleList {
                list: vec![RoleKey::new(updater)],
            },
        );
    }
    let config = AuthConfig {
        function_auth: Default::default(),
        method_auth: MethodAuthTemplate::StaticRoleDefinition(StaticRoleDefinition {
            roles: RoleSpecification::Normal(roles),
            methods: index_map_new(),
        }),
    };
    let template_key = scrypto_encode(&BlueprintVersionKey::new_default("Thing")).unwrap();
    store
        .seed(&[
            row(&c, 0, &[0], 2, type_info_row(package_address, "Thing")),
            row(
                &c,
                5,
                &[0],
                2,
                field_row(&OwnerRoleEntry::new(
                    AccessRule::AllowAll,
                    OwnerRoleUpdater::Owner,
                )),
            ),
            row(
                &c,
                6,
                &role_key(ModuleId::Main, "minter"),
                5,
                entry_row(&AccessRule::DenyAll),
            ),
            row(&c, 6, &role_key(ModuleId::Main, "minter"), 9, vec![]),
            row(
                &c,
                6,
                &role_key(ModuleId::Metadata, "metadata_setter"),
                5,
                entry_row(&AccessRule::AllowAll),
            ),
            row(&package, 68, &template_key, 1, entry_row(&config)),
        ])
        .unwrap();
    let info = entity_info(&store, &c, 6).unwrap().unwrap();
    let roles = role_assignments(&store, &enc, &c, &info, 6)
        .unwrap()
        .unwrap();
    assert_eq!(
        roles["owner"],
        json!({"rule": {"type": "AllowAll"}, "updater": "Owner"})
    );
    let entries = roles["entries"].as_array().unwrap();
    let names: Vec<_> = entries
        .iter()
        .map(|e| e["role_key"]["name"].as_str().unwrap())
        .collect();
    // Main roles by length then bytes (as Postgres' jsonb keeps them), then the modules'.
    assert_eq!(
        names,
        [
            "burner",
            "minter",
            "minter_updater",
            "metadata_locker",
            "metadata_locker_updater",
            "metadata_setter",
            "metadata_setter_updater",
        ]
    );
    assert_eq!(
        entries[0]["updater_roles"],
        json!([{"name": "burner", "module": "Main"}])
    );
    assert_eq!(entries[0]["assignment"], json!({"resolution": "Owner"}));
    assert_eq!(
        entries[1]["assignment"],
        json!({"resolution": "Explicit", "explicit_rule": {"type": "DenyAll"}})
    );
    assert_eq!(
        entries[5]["assignment"],
        json!({"resolution": "Explicit", "explicit_rule": {"type": "AllowAll"}})
    );
    // The minter's rule was taken away at 9: left to the owner again.
    let later = role_assignments(&store, &enc, &c, &info, 9)
        .unwrap()
        .unwrap();
    assert_eq!(
        later["entries"][1]["assignment"],
        json!({"resolution": "Owner"})
    );
    // Before its owner role was written, no role assignments.
    assert!(
        role_assignments(&store, &enc, &c, &info, 1)
            .unwrap()
            .is_none()
    );
}

#[test]
fn an_account_s_details_hold_its_deposit_rule_and_royalty_config() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let account = node(EntityType::GlobalAccount, 4);
    // `AccountSubstate { default_deposit_rule: Reject }`.
    let state = ScryptoValue::Tuple {
        fields: vec![ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![],
        }],
    };
    store
        .seed(&[
            row(
                &account,
                0,
                &[0],
                2,
                type_info_row(ACCOUNT_PACKAGE, "Account"),
            ),
            row(&account, 64, &[0], 2, field_row(&state)),
        ])
        .unwrap();
    let opt_ins = DetailsOptIns {
        royalty_config: true,
        ..DetailsOptIns::default()
    };
    let details = entity_details(&store, &enc, &account, 3, opt_ins)
        .unwrap()
        .unwrap();
    assert_eq!(details["type"], "Component");
    assert_eq!(details["blueprint_name"], "Account");
    assert_eq!(details["blueprint_version"], "1.0.0");
    assert_eq!(
        details["package_address"],
        enc.encode(ACCOUNT_PACKAGE.as_node_id().as_bytes()).unwrap()
    );
    assert_eq!(details["state"], json!({"default_deposit_rule": "Reject"}));
    assert_eq!(details["royalty_config"], json!({"is_enabled": false}));
    // No owner role in the index: no role assignments.
    assert!(details.get("role_assignments").is_none());
    // Before the account existed, no details.
    assert!(
        entity_details(&store, &enc, &account, 1, opt_ins)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_validator_s_sorted_key_is_written_with_its_database_sort_key() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let vault = Own(node(EntityType::InternalFungibleVault, 5));
    let resource =
        ResourceAddress::new_or_panic(node(EntityType::GlobalFungibleResourceManager, 6).0);
    let key =
        hex::decode("5c80837f60af0e907b2075d3e13a71ab68fc72059cb772bce769bc3d8db34577").unwrap();
    let state = ValidatorState {
        sorted_key: Some(([0xd8, 0x24], key)),
        key: Secp256k1PublicKey([2; 33]),
        is_registered: true,
        accepts_delegated_stake: false,
        validator_fee_factor: Decimal::ONE,
        validator_fee_change_request: None,
        stake_unit_resource: resource,
        stake_xrd_vault_id: vault,
        claim_nft: resource,
        pending_xrd_withdraw_vault_id: vault,
        locked_owner_stake_unit_vault_id: vault,
        pending_owner_stake_unit_unlock_vault_id: vault,
        pending_owner_stake_unit_withdrawals: BTreeMap::from([(Epoch::of(7), Decimal::from(3))]),
        already_unlocked_owner_stake_unit_amount: Decimal::ZERO,
    };
    let json = validator_json(&enc, &state).unwrap();
    // As the Gateway recorded it for this key.
    assert_eq!(
        json["sorted_key"]["db_sort_key_hex"],
        "d824b03c9041ec55fe93c2eb5a9b142eddb955d1849b5c80837f60af0e907b2075d3e13a71ab68fc72059cb772bce769bc3d8db34577"
    );
    assert_eq!(json["sorted_key"]["sort_prefix_hex"], "d824");
    assert_eq!(json["validator_fee_factor"], "1");
    assert_eq!(json["validator_fee_change_request"], Value::Null);
    assert_eq!(
        json["pending_owner_stake_unit_withdrawals"],
        json!([{"epoch_unlocked": 7, "stake_unit_amount": "3"}])
    );
    assert_eq!(
        json["stake_xrd_vault"]["entity_type"],
        "InternalFungibleVault"
    );
    assert_eq!(json["stake_xrd_vault"]["is_global"], false);
}

#[test]
fn a_royalty_vault_is_found_where_its_entity_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let component = node(EntityType::GlobalGenericComponent, 1);
    let package = node(EntityType::GlobalPackage, 2);
    let (v1, v2) = (
        node(EntityType::InternalFungibleVault, 3),
        node(EntityType::InternalFungibleVault, 4),
    );
    store
        .seed(&[
            row(&component, 3, &[0], 2, field_row(&(Own(v1),))),
            row(&package, 64, &[0], 2, field_row(&(Own(v2),))),
        ])
        .unwrap();
    assert_eq!(royalty_vault(&store, &component, 5).unwrap(), Some(v1));
    assert_eq!(royalty_vault(&store, &package, 5).unwrap(), Some(v2));
    assert_eq!(royalty_vault(&store, &component, 1).unwrap(), None);
}

#[test]
fn a_pool_s_state_is_the_gateway_s() {
    // Real pools of each kind, their state built from the vaults and resources the Gateway
    // gave for them, read back as the Gateway's JSON.
    let recorded: Value =
        serde_json::from_str(&radixd_testdata::text("gateway-mainnet/pool-states.json").unwrap())
            .unwrap();
    let network = NetworkDefinition::mainnet();
    let enc = AddressBech32Encoder::new(&network);
    let dec = radix_common::address::AddressBech32Decoder::new(&network);
    let id = |address: &Value| {
        let (_, bytes) = dec.validate_and_decode(address.as_str().unwrap()).unwrap();
        NodeId(bytes.try_into().unwrap())
    };
    let reference = |address: &Value| ScryptoValue::Custom {
        value: ScryptoCustomValue::Reference(Reference(id(address))),
    };
    // `Vault(Own)` and `ResourceManager(ResourceAddress)`: newtypes, one-field tuples.
    let vault = |reference: &Value| ScryptoValue::Tuple {
        fields: vec![ScryptoValue::Custom {
            value: ScryptoCustomValue::Own(Own(id(&reference["entity_address"]))),
        }],
    };
    let manager = |address: &Value| ScryptoValue::Tuple {
        fields: vec![reference(address)],
    };
    let items = recorded["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    for item in items {
        let name = item["blueprint_name"].as_str().unwrap();
        let state = &item["state"];
        let vaults = match name {
            "OneResourcePool" => vault(&state["vault"]),
            "TwoResourcePool" => ScryptoValue::Array {
                element_value_kind: ValueKind::Tuple,
                elements: state["vaults"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| ScryptoValue::Tuple {
                        fields: vec![reference(&v["resource_address"]), vault(&v["vault"])],
                    })
                    .collect(),
            },
            _ => ScryptoValue::Map {
                key_value_kind: ValueKind::Custom(ScryptoCustomValueKind::Reference),
                value_value_kind: ValueKind::Tuple,
                entries: state["vaults"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| (reference(&v["resource_address"]), vault(&v["vault"])))
                    .collect(),
            },
        };
        let substate = ScryptoValue::Tuple {
            fields: vec![vaults, manager(&state["pool_unit_resource_address"])],
        };
        let ours = native_state(&enc, POOL_PACKAGE, name, &field_row(&substate)).unwrap();
        assert_eq!(ours.as_ref(), Some(state), "{name}");
        // A state of another shape is refused, not guessed at.
        let wrong = ScryptoValue::Tuple {
            fields: vec![manager(&state["pool_unit_resource_address"])],
        };
        assert!(matches!(
            native_state(&enc, POOL_PACKAGE, name, &field_row(&wrong)),
            Err(DataError::Malformed)
        ));
    }
}
