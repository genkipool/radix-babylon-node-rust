#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::{Batch, Store, Table, package_touch_key, substate_key};
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{Dated, last_writes, touch_rows};

use radixd_ledger_types::test_support::receipt_with;
use radixd_ledger_types::test_support::test_node as node;

fn bp(name: &str) -> Vec<u8> {
    scrypto_encode(name).unwrap()
}

/// A receipt creating, in `package`'s partition 65, the blueprints `names` in that order.
fn receipt(package: NodeId, names: &[&str]) -> LedgerTransactionReceipt {
    receipt_with(names.iter().map(|name| {
        let create = SubstateChangeAction::Create { new: vec![0] };
        (package, 65, SubstateKey::Map(bp(name)), create)
    }))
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
    let at = |place| package_touch_key(package.as_bytes(), 7, place);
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

#[test]
fn each_dating_adds_to_its_own_count() {
    let (mut confirmed, mut unconfirmed, mut unverifiable) = (0, 0, 0);
    for dated in [
        Dated::Confirmed,
        Dated::Unconfirmed(3),
        Dated::Unconfirmed(4),
        Dated::Unverifiable,
        Dated::Unverifiable,
    ] {
        dated.count(&mut confirmed, &mut unconfirmed, &mut unverifiable);
    }
    assert_eq!((confirmed, unconfirmed, unverifiable), (1, 7, 2));
}

#[test]
fn a_version_s_dating_adds_to_its_own_count() {
    let (mut confirmed, mut unconfirmed, mut unverifiable) = (5, 6, 7);
    for dated in [Dated::Confirmed, Dated::Unconfirmed(3), Dated::Unverifiable] {
        dated.count(&mut confirmed, &mut unconfirmed, &mut unverifiable);
    }
    assert_eq!((confirmed, unconfirmed, unverifiable), (6, 9, 8));
}
