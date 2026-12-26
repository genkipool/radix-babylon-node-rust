#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::network::NetworkDefinition;
use radix_common::prelude::{
    BlueprintId, Own, PackageAddress, Reference, ScryptoCustomValueKind, ScryptoEncode, ValueKind,
    index_map_new, index_set_new,
};
use radix_engine_interface::blueprints::package::{BlueprintVersion, StaticRoleDefinition};
use radix_engine_interface::blueprints::resource::{OwnerRoleUpdater, RoleKey, RoleList};
use radix_engine_interface::types::{BlueprintInfo, OuterObjectInfo};
use radixd_index_store::Store;

use super::state_json::native_state;
use super::validator::{FeeChange, ValidatorState, validator_json};
use std::collections::BTreeMap;

use radix_common::constants::{ACCOUNT_PACKAGE, POOL_PACKAGE};
use radix_common::data::scrypto::{
    ScryptoCustomValue, ScryptoValue, scrypto_decode, scrypto_encode,
};
use radix_common::prelude::{Epoch, ResourceAddress, Secp256k1PublicKey};
use radix_common::types::RoyaltyAmount;
use radix_engine_interface::api::{AttachedModuleId, ModuleId};
use radix_engine_interface::blueprints::package::{
    AuthConfig, BlueprintVersionKey, MethodAuthTemplate, RoleSpecification,
};
use radix_engine_interface::blueprints::resource::{AccessRule, ModuleRoleKey, OwnerRoleEntry};
use radix_engine_interface::types::ObjectType;
use radixd_index_store::{Table, substate_key};

use super::*;
use crate::substates::map_at;
use crate::support_tests::TableRow;

use radixd_ledger_types::test_support::test_node as node;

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
pub(crate) fn field_row(v: &impl ScryptoEncode) -> Vec<u8> {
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
    type_info_row_with(package, blueprint, &[])
}

/// [`type_info_row`] with `more` attached modules besides metadata and roles.
fn type_info_row_with(
    package: PackageAddress,
    blueprint: &str,
    more: &[AttachedModuleId],
) -> Vec<u8> {
    let mut modules = index_map_new();
    modules.insert(AttachedModuleId::Metadata, BlueprintVersion::default());
    modules.insert(
        AttachedModuleId::RoleAssignment,
        BlueprintVersion::default(),
    );
    for module in more {
        modules.insert(*module, BlueprintVersion::default());
    }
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

/// The records of `two-way-links.jsonl.zst`.
pub(super) fn linked_records() -> Vec<Value> {
    records("two-way-links.jsonl.zst")
}

/// The records of one of the Gateway's recorded files.
pub(super) fn records(file: &str) -> Vec<Value> {
    let path = radixd_testdata::mainnet_dir()
        .join("../gateway-mainnet")
        .join(file);
    let text = String::from_utf8(radixd_testdata::read(path).unwrap()).unwrap();
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The node of a mainnet address.
pub(super) fn mainnet_node(address: &Value) -> NodeId {
    node_in(&NetworkDefinition::mainnet(), address)
}

/// The network a record says it is from.
pub(super) fn network_of(record: &Value) -> NetworkDefinition {
    match record["network"].as_str().unwrap() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => panic!("{other}"),
    }
}

/// The node of an address of `network`.
pub(super) fn node_in(network: &NetworkDefinition, address: &Value) -> NodeId {
    let dec = radix_common::address::AddressBech32Decoder::new(network);
    let (_, bytes) = dec.validate_and_decode(address.as_str().unwrap()).unwrap();
    NodeId(bytes.try_into().unwrap())
}

/// A pool's state as the node keeps it: its vaults, each with its resource (that of a
/// `OneResourcePool` is not told), and its units' resource.
pub(super) fn pool_state(
    name: &str,
    vaults: &[(Option<NodeId>, NodeId)],
    unit: NodeId,
) -> ScryptoValue {
    let reference = |id: NodeId| ScryptoValue::Custom {
        value: ScryptoCustomValue::Reference(Reference(id)),
    };
    // `Vault(Own)` and `ResourceManager(ResourceAddress)`: newtypes, one-field tuples.
    let newtype = |value| ScryptoValue::Tuple {
        fields: vec![value],
    };
    let vault = |id: NodeId| {
        newtype(ScryptoValue::Custom {
            value: ScryptoCustomValue::Own(Own(id)),
        })
    };
    let pairs = vaults
        .iter()
        .map(|(resource, v)| (resource.map(reference), vault(*v)));
    let vaults = match name {
        "OneResourcePool" => vault(vaults[0].1),
        "TwoResourcePool" => ScryptoValue::Array {
            element_value_kind: ValueKind::Tuple,
            elements: pairs
                .map(|(resource, vault)| ScryptoValue::Tuple {
                    fields: vec![resource.unwrap(), vault],
                })
                .collect(),
        },
        _ => ScryptoValue::Map {
            key_value_kind: ValueKind::Custom(ScryptoCustomValueKind::Reference),
            value_value_kind: ValueKind::Tuple,
            entries: pairs
                .map(|(resource, vault)| (resource.unwrap(), vault))
                .collect(),
        },
    };
    ScryptoValue::Tuple {
        fields: vec![vaults, newtype(reference(unit))],
    }
}

pub(super) fn row(
    node: &NodeId,
    partition: u8,
    key: &[u8],
    version: u64,
    value: Vec<u8>,
) -> TableRow {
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
    assert_eq!(substate_at(&store.view(), &c, 64, &[0], 4).unwrap(), None);
    assert_eq!(
        substate_at(&store.view(), &c, 64, &[0], 5).unwrap(),
        Some(vec![1])
    );
    assert_eq!(
        substate_at(&store.view(), &c, 64, &[0], 20).unwrap(),
        Some(vec![2])
    );
    assert_eq!(
        substate_at(&store.view(), &c, 64, &[1], 7).unwrap(),
        Some(vec![3])
    );
    // Deleted at 8.
    assert_eq!(substate_at(&store.view(), &c, 64, &[1], 8).unwrap(), None);
    // Another key's row is not this one's.
    assert_eq!(substate_at(&store.view(), &c, 64, &[2], 20).unwrap(), None);
    assert_eq!(
        map_at(&store.view(), &c, 6, 4).unwrap(),
        [(k(1), vec![4]), (k(2), vec![6])]
    );
    assert_eq!(map_at(&store.view(), &c, 6, 7).unwrap(), [(k(1), vec![5])]);
    assert_eq!(
        map_at(&store.view(), &c, 6, 9).unwrap(),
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
    let info = entity_info(&store.view(), &c, 6).unwrap().unwrap();
    let roles = role_assignments(&store.view(), &enc, &c, &info, 6)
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
    let later = role_assignments(&store.view(), &enc, &c, &info, 9)
        .unwrap()
        .unwrap();
    assert_eq!(
        later["entries"][1]["assignment"],
        json!({"resolution": "Owner"})
    );
    // Before its owner role was written, no role assignments.
    assert!(
        role_assignments(&store.view(), &enc, &c, &info, 1)
            .unwrap()
            .is_none()
    );
}

/// The details of particular entity kinds: accounts, validators, royalty vaults, pools.
#[path = "details_state_entity_tests.rs"]
mod entities;
