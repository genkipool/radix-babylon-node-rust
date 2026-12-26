#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::constants::{ACCOUNT_PACKAGE, PACKAGE_PACKAGE};
use radix_common::network::NetworkDefinition;
use radix_common::prelude::{GlobalAddress, PackageAddress};
use radixd_index_store::{Store, Table, kv_entry_value, node_entry_key};
use radixd_ledger_types::test_support::test_node as node;

use super::super::tests::{linked_records, mainnet_node as id};
use super::*;
use crate::support_tests::TableRow;

fn metadata_row(node: &NodeId, key: &str, version: u64, value: Option<&[u8]>) -> TableRow {
    let key = radix_common::data::scrypto::scrypto_encode(key).unwrap();
    let mut row_key = node_entry_key(node.as_bytes(), &key);
    row_key.extend(version.to_be_bytes());
    (Table::MetadataEntry, row_key, kv_entry_value(value, false))
}

fn named(node: &NodeId, key: &str, version: u64, value: &MetadataValue) -> TableRow {
    let raw = radix_common::data::scrypto::scrypto_encode(value).unwrap();
    metadata_row(node, key, version, Some(&raw))
}

fn one(node: &NodeId) -> MetadataValue {
    MetadataValue::GlobalAddress(GlobalAddress::new_or_panic(node.0))
}

fn list(nodes: &[NodeId]) -> MetadataValue {
    let addresses = nodes.iter().map(|n| GlobalAddress::new_or_panic(n.0));
    MetadataValue::GlobalAddressArray(addresses.collect())
}

fn marker() -> MetadataValue {
    MetadataValue::String("dapp definition".into())
}

fn names(blueprints: &[&str]) -> MetadataValue {
    MetadataValue::StringArray(blueprints.iter().map(ToString::to_string).collect())
}

fn text(node: &NodeId) -> String {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    enc.encode(node.as_bytes()).unwrap()
}

/// What is set on the details of `node`, of the blueprint `Bp` of `package`, at `at`.
fn links(rows: &[TableRow], node: &NodeId, package: &NodeId, at: u64) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.seed(rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let blueprint = BlueprintId::new(&PackageAddress::new_or_panic(package.0), "Bp");
    let mut told = json!({});
    DappLinks::new(&store.view(), at)
        .put(&enc, node, &blueprint, &mut told)
        .unwrap();
    told
}

fn account(n: u8) -> NodeId {
    node(EntityType::GlobalAccount, n)
}

fn package() -> NodeId {
    node(EntityType::GlobalPackage, 9)
}

/// 646 entities of mainnet at one version, everything their links name among them, answer the
/// links the Gateway gave: 165 direct ones, 63 resources, 17 dApps (one with its locker), and
/// none for the rest, many of which name a dApp that does not name them.
#[test]
fn mainnet_entities_have_the_gateway_s_links() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let mut entities = linked_records();
    entities.retain(|r| r.get("address").is_some());
    let mut rows = Vec::new();
    for entity in &entities {
        for (key, raw) in entity["metadata"].as_object().into_iter().flatten() {
            let raw = hex::decode(raw.as_str().unwrap()).unwrap();
            rows.push(metadata_row(&id(&entity["address"]), key, 1, Some(&raw)));
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.seed(&rows).unwrap();
    let view = store.view();
    let mut links = DappLinks::new(&view, 1);
    // The Gateway lists a dApp's entities in no fixed order.
    let sorted = |told: &mut Value| {
        if let Some(items) = told
            .pointer_mut("/two_way_linked_dapp_details/entities/items")
            .and_then(Value::as_array_mut)
        {
            items.sort_by_key(|i| i["entity_address"].to_string());
        }
    };
    let mut linked = 0;
    for entity in &entities {
        let blueprint = match entity["blueprint"].as_array() {
            Some(b) => BlueprintId::new(
                &PackageAddress::new_or_panic(id(&b[0]).0),
                b[1].as_str().unwrap(),
            ),
            None => BlueprintId::new(&PACKAGE_PACKAGE, "Package"),
        };
        let mut want = entity["details"].clone();
        want.as_object_mut()
            .unwrap()
            .remove("native_resource_details");
        let mut told = json!({});
        let address = id(&entity["address"]);
        links.put(&enc, &address, &blueprint, &mut told).unwrap();
        sorted(&mut told);
        sorted(&mut want);
        assert_eq!(told, want, "{}", entity["address"]);
        linked += usize::from(told != json!({}));
    }
    assert_eq!((entities.len(), linked), (646, 247));
}

/// A component is linked by its own metadata, else by its package's when that one shares its
/// link with the component's blueprint.
#[test]
fn a_component_may_be_linked_by_its_blueprint() {
    let (dapp, other) = (account(1), account(2));
    let component = node(EntityType::GlobalGenericComponent, 3);
    let mut rows = vec![
        named(&dapp, "account_type", 1, &marker()),
        named(&dapp, CLAIMED_ENTITIES, 1, &list(&[package()])),
        named(&package(), DAPP_DEFINITION, 1, &one(&dapp)),
        named(&package(), "enable_blueprint_linking", 2, &names(&["Bp"])),
        named(
            &package(),
            "enable_blueprint_linking",
            4,
            &names(&["Other"]),
        ),
    ];
    assert_eq!(links(&rows, &component, &package(), 1), json!({}));
    let by_blueprint = json!({
        "two_way_linked_dapp_address": text(&dapp),
        "blueprint_linked_dapp_address": text(&dapp),
    });
    assert_eq!(links(&rows, &component, &package(), 2), by_blueprint);
    assert_eq!(links(&rows, &component, &package(), 4), json!({}));
    // The package itself.
    let told = links(&rows, &package(), PACKAGE_PACKAGE.as_node_id(), 2);
    assert_eq!(told, json!({"two_way_linked_dapp_address": text(&dapp)}));
    // The dApp tells which blueprints its package shares the link with.
    let told = links(&rows, &dapp, ACCOUNT_PACKAGE.as_node_id(), 2);
    let entities = json!([{"entity_address": text(&package()), "auto_link_blueprints": ["Bp"]}]);
    assert_eq!(
        told,
        json!({"two_way_linked_dapp_details": {"entities": {"items": entities}}})
    );
    // Its own link leads.
    rows.extend([
        named(&component, DAPP_DEFINITION, 2, &one(&other)),
        named(&other, "account_type", 2, &marker()),
        named(&other, CLAIMED_ENTITIES, 2, &list(&[component])),
    ]);
    let told = links(&rows, &component, &package(), 3);
    assert_eq!(told["two_way_linked_dapp_address"], text(&other));
    assert_eq!(told["direct_linked_dapp_address"], text(&other));
    assert_eq!(told["blueprint_linked_dapp_address"], text(&dapp));
}

/// Two dApps are partners when each lists the other and both are marked as dApps.
#[test]
fn partner_dapps_name_each_other() {
    let (dapp, partner, silent, unmarked) = (account(1), account(2), account(3), account(4));
    let mut rows = vec![
        named(&dapp, "account_type", 1, &marker()),
        named(
            &dapp,
            DAPP_DEFINITIONS,
            1,
            &list(&[silent, unmarked, partner]),
        ),
        named(&partner, "account_type", 1, &marker()),
        named(&partner, DAPP_DEFINITIONS, 1, &list(&[dapp])),
        named(&silent, "account_type", 1, &marker()),
        named(&unmarked, DAPP_DEFINITIONS, 1, &list(&[dapp])),
    ];
    let accounts = ACCOUNT_PACKAGE.as_node_id();
    let want = |n: &NodeId| {
        let items = json!([{"dapp_address": text(n)}]);
        json!({"two_way_linked_dapp_details": {"dapps": {"items": items}}})
    };
    assert_eq!(links(&rows, &dapp, accounts, 1), want(&partner));
    assert_eq!(links(&rows, &partner, accounts, 1), want(&dapp));
    assert_eq!(links(&rows, &unmarked, accounts, 1), json!({}));
    // The mark removed: no dApp, no links.
    rows.push(metadata_row(&dapp, "account_type", 2, None));
    assert_eq!(links(&rows, &dapp, accounts, 2), json!({}));
    assert_eq!(links(&rows, &partner, accounts, 2), json!({}));
}

/// A dApp's locker is told when it is a locker, names the dApp and is claimed by it.
#[test]
fn a_dapp_s_locker_is_claimed_and_names_it() {
    let dapp = account(1);
    let locker = node(EntityType::GlobalAccountLocker, 2);
    let component = node(EntityType::GlobalGenericComponent, 3);
    let locker_told = |main: &NodeId, claimed: &[NodeId], names: &[NodeId]| {
        let mut rows = vec![
            named(&dapp, "account_type", 1, &marker()),
            named(&dapp, "account_locker", 1, &one(main)),
            named(&dapp, CLAIMED_ENTITIES, 1, &list(claimed)),
        ];
        rows.extend(
            names
                .iter()
                .map(|n| named(n, DAPP_DEFINITION, 1, &one(&dapp))),
        );
        let told = links(&rows, &dapp, ACCOUNT_PACKAGE.as_node_id(), 1);
        told["two_way_linked_dapp_details"]["primary_locker"].clone()
    };
    assert_eq!(locker_told(&locker, &[locker], &[locker]), text(&locker));
    assert_eq!(locker_told(&locker, &[component], &[locker]), Value::Null);
    assert_eq!(locker_told(&locker, &[locker], &[]), Value::Null);
    let told = locker_told(&component, &[component], &[component]);
    assert_eq!(told, Value::Null);
}

/// An account is never part of another dApp, and a value of another type names nothing.
#[test]
fn accounts_and_values_of_another_type_are_not_linked() {
    let (dapp, claimed) = (account(1), account(2));
    let resource = node(EntityType::GlobalFungibleResourceManager, 3);
    let rows = [
        named(&dapp, "account_type", 1, &marker()),
        named(&dapp, CLAIMED_ENTITIES, 1, &list(&[claimed, resource])),
        named(&claimed, DAPP_DEFINITION, 1, &one(&dapp)),
        named(&claimed, DAPP_DEFINITIONS, 1, &list(&[dapp])),
        named(&resource, DAPP_DEFINITIONS, 1, &one(&dapp)),
        named(&resource, DAPP_DEFINITIONS, 2, &list(&[dapp])),
    ];
    let accounts = ACCOUNT_PACKAGE.as_node_id();
    assert_eq!(links(&rows, &claimed, accounts, 1), json!({}));
    assert_eq!(links(&rows, &dapp, accounts, 1), json!({}));
    assert_eq!(links(&rows, &resource, accounts, 1), json!({}));
    let told = links(&rows, &resource, accounts, 2);
    let items = json!([{"dapp_address": text(&dapp)}]);
    assert_eq!(told, json!({"two_way_linked_dapps": {"items": items}}));
}
