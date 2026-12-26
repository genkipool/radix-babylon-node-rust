#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::{Batch, Store, Table, package_touch_key};

use super::blueprint_order;

#[test]
fn a_later_write_moves_a_blueprint_first_and_earlier_versions_keep_their_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut bytes = [1u8; NodeId::LENGTH];
    bytes[0] = EntityType::GlobalPackage as u8;
    let package = NodeId(bytes);
    let mut other = bytes;
    other[1] = 2;
    let bp = |n: &str| scrypto_encode(n).unwrap();
    let mut rows = Batch::new(1, 1);
    for (p, version, place, name) in [
        (&package, 10, 0, "A"),
        (&package, 10, 1, "B"),
        (&package, 10, 2, "C"),
        (&package, 20, 0, "A"),
        (&NodeId(other), 15, 0, "Z"),
    ] {
        rows.put(
            Table::PackageBlueprintTouch,
            package_touch_key(p.as_bytes(), version, place),
            bp(name),
        );
    }
    store.commit(&rows).unwrap();
    let order = |at| blueprint_order(&store.view(), &package, at).unwrap();
    assert_eq!(order(20), [bp("A"), bp("C"), bp("B")]);
    assert_eq!(order(19), [bp("C"), bp("B"), bp("A")]);
    assert!(order(9).is_empty());
}

/// A blueprint whose definition the index does not hold at that version is not told.
#[test]
fn a_blueprint_without_a_definition_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let package = radixd_ledger_types::test_support::test_node(EntityType::GlobalPackage, 1);
    let name = radix_engine_interface::blueprints::package::BlueprintVersionKey::new_default("A");
    let mut rows = Batch::new(1, 1);
    rows.put(
        Table::PackageBlueprintTouch,
        package_touch_key(package.as_bytes(), 10, 0),
        scrypto_encode(&name).unwrap(),
    );
    store.commit(&rows).unwrap();
    let view = store.view();
    assert_eq!(blueprint_order(&view, &package, 10).unwrap().len(), 1);
    assert!(super::definitions(&view, &package, 10).unwrap().is_empty());
}
