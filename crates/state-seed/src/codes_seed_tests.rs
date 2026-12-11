#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::{Table, package_blueprint_touch_key};
use radixd_ledger_types::{
    ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    LedgerTransactionReceipt, SubstateChangeAction,
};

use super::{Dated, touch_rows};

fn package(n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = EntityType::GlobalPackage as u8;
    NodeId(bytes)
}

/// A receipt writing, in `package`'s partition 69, the code hashes `bytes` in that order (a
/// deletion for those `deleted`).
fn receipt(package: NodeId, writes: &[(u8, bool)]) -> LedgerTransactionReceipt {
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
    for &(b, deleted) in writes {
        let change = if deleted {
            SubstateChangeAction::Delete { previous: vec![0] }
        } else {
            SubstateChangeAction::Create { new: vec![0] }
        };
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(package)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(69))
            .or_insert_with(index_map_new)
            .insert(
                SubstateKey::Map(scrypto_encode(&Hash([b; 32])).unwrap()),
                change,
            );
    }
    r
}

#[test]
fn a_receipt_gives_the_places_and_what_it_does_not_name_follows() {
    let p = package(1);
    let row = |place, b: u8| {
        (
            Table::PackageCodeTouch,
            package_blueprint_touch_key(p.as_bytes(), 7, place),
            [&[b; 32][..], &[0]].concat(),
        )
    };

    // The receipt's order wins; a hash it deletes is not listed.
    let r = receipt(p, &[(3, false), (1, false), (5, true)]);
    let (rows, dated) = touch_rows(&p, 7, &[[1; 32], [3; 32]], Some(&r));
    assert_eq!(dated, Dated::Confirmed);
    assert_eq!(rows, [row(0, 3), row(1, 1)]);

    // A leaf rewritten without a write in the receipt: after the receipt's, in key order.
    let r = receipt(p, &[(3, false)]);
    let (rows, dated) = touch_rows(&p, 7, &[[1; 32], [2; 32], [3; 32]], Some(&r));
    assert_eq!(dated, Dated::Unconfirmed(2));
    assert_eq!(rows, [row(0, 3), row(1, 1), row(2, 2)]);

    // Another package's writes do not count.
    let r = receipt(package(2), &[(1, false)]);
    let (rows, dated) = touch_rows(&p, 7, &[[1; 32]], Some(&r));
    assert_eq!(dated, Dated::Unconfirmed(1));
    assert_eq!(rows, [row(0, 1)]);

    // No receipt: key order.
    let (rows, dated) = touch_rows(&p, 7, &[[1; 32], [2; 32]], None);
    assert_eq!(dated, Dated::Unverifiable);
    assert_eq!(rows, [row(0, 1), row(1, 2)]);
}
