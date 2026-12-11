#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::{Batch, Store, Table, package_blueprint_touch_key, substate_key};
use radixd_ledger_types::{
    ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    LedgerTransactionReceipt, SubstateChangeAction,
};

use super::{Dated, last_writes, touch_rows};

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

fn bp(name: &str) -> Vec<u8> {
    scrypto_encode(name).unwrap()
}

/// A receipt creating, in `package`'s partition 65, the blueprints `names` in that order.
fn receipt(package: NodeId, names: &[&str]) -> LedgerTransactionReceipt {
    let mut r = LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: vec![],
    };
    for name in names {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(package)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(65))
            .or_insert_with(index_map_new)
            .insert(
                SubstateKey::Map(bp(name)),
                SubstateChangeAction::Create { new: vec![0] },
            );
    }
    r
}

#[test]
fn each_blueprint_is_dated_by_the_newest_of_its_four_substates() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let package = node(EntityType::GlobalPackage, 1);
    let component = node(EntityType::GlobalGenericComponent, 2);
    let mut rows = Batch::new(1, 1);
    for (n, partition, name, version) in [
        (package, 65, "A", 10),
        (package, 68, "A", 30),
        (package, 65, "B", 10),
        (package, 66, "B", 20),
        (package, 65, "C", 30),
        // Not blueprint substates: the package's fields and code types, a component's.
        (package, 64, "D", 50),
        (package, 69, "D", 50),
        (component, 65, "E", 50),
    ] {
        rows.put(
            Table::Substate,
            substate_key(n.as_bytes(), partition, &bp(name), version),
            vec![1],
        );
    }
    store.commit(&rows).unwrap();
    let got = last_writes(&store, 65..=68).unwrap();
    assert_eq!(got.len(), 1);
    let by_version = &got[&package];
    assert_eq!(
        by_version.iter().collect::<Vec<_>>(),
        [(&20, &vec![bp("B")]), (&30, &vec![bp("A"), bp("C")])]
    );
}

#[test]
fn a_receipt_gives_the_places_and_what_it_does_not_name_follows() {
    let package = node(EntityType::GlobalPackage, 1);
    let other = node(EntityType::GlobalPackage, 2);
    let at = |place| package_blueprint_touch_key(package.as_bytes(), 7, place);
    let row = |place, name| (Table::PackageBlueprintTouch, at(place), bp(name));

    // The receipt's order wins, and it names a blueprint dated elsewhere too.
    let r = receipt(package, &["C", "A", "B"]);
    let (rows, dated) = touch_rows(&package, 7, &[bp("A"), bp("C")], Some(&r));
    assert_eq!(dated, Dated::Confirmed);
    assert_eq!(rows, [row(0, "C"), row(1, "A"), row(2, "B")]);

    // A leaf rewritten without a write in the receipt: after the receipt's, in key order.
    let r = receipt(package, &["C"]);
    let (rows, dated) = touch_rows(&package, 7, &[bp("A"), bp("B"), bp("C")], Some(&r));
    assert_eq!(dated, Dated::Unconfirmed(2));
    assert_eq!(rows, [row(0, "C"), row(1, "A"), row(2, "B")]);

    // Another package's writes do not count.
    let r = receipt(other, &["B"]);
    let (rows, dated) = touch_rows(&package, 7, &[bp("B")], Some(&r));
    assert_eq!(dated, Dated::Unconfirmed(1));
    assert_eq!(rows, [row(0, "B")]);

    // No receipt: key order.
    let (rows, dated) = touch_rows(&package, 7, &[bp("A"), bp("B")], None);
    assert_eq!(dated, Dated::Unverifiable);
    assert_eq!(rows, [row(0, "A"), row(1, "B")]);
}
