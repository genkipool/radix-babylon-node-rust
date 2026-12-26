#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{SubstateWrite, kept, substate_writes};
use crate::tests::{node, receipt};
use radixd_ledger_types::test_support::receipt_with;

fn writing(
    changes: Vec<(NodeId, u8, SubstateKey, SubstateChangeAction)>,
) -> LedgerTransactionReceipt {
    receipt_with(changes)
}

#[test]
fn only_the_details_substates_of_global_entities_are_kept() {
    let component = node(EntityType::GlobalGenericComponent, 1);
    let package = node(EntityType::GlobalPackage, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let consensus = node(EntityType::GlobalConsensusManager, 4);
    let account = node(EntityType::GlobalAccount, 5);
    let tracker = node(EntityType::GlobalTransactionTracker, 6);
    let f = SubstateKey::Field;
    for (n, p, k, keep) in [
        (component, 0, f(0), true),
        (component, 0, f(1), false),
        (component, 2, SubstateKey::Map(vec![1]), false),
        (component, 3, f(0), true),
        (component, 4, SubstateKey::Map(vec![1]), true),
        (component, 5, f(0), true),
        (component, 6, SubstateKey::Map(vec![1]), true),
        (component, 64, f(0), true),
        (component, 64, SubstateKey::Map(vec![1]), false),
        (component, 6, f(0), false),
        (component, 65, SubstateKey::Map(vec![1]), false),
        (account, 65, SubstateKey::Map(vec![1]), false),
        (package, 65, SubstateKey::Map(vec![1]), true),
        (package, 68, SubstateKey::Map(vec![1]), true),
        (package, 69, SubstateKey::Map(vec![1]), true),
        (package, 70, SubstateKey::Map(vec![1]), false),
        (vault, 64, f(0), false),
        (consensus, 0, f(0), true),
        (consensus, 5, f(0), true),
        (consensus, 6, SubstateKey::Map(vec![1]), true),
        (consensus, 64, f(2), false),
        (consensus, 64, f(3), true),
        (consensus, 64, f(4), false),
        (consensus, 65, f(3), false),
        (tracker, 0, f(0), true),
        (tracker, 5, f(0), true),
        (tracker, 64, f(0), false),
        (tracker, 65, SubstateKey::Map(vec![1]), false),
    ] {
        assert_eq!(kept(&n, p, &k), keep, "{n:?} {p} {k:?}");
    }
    // A node id of no entity type, and a sorted key (no kept partition holds one).
    let untyped = NodeId([0; NodeId::LENGTH]);
    assert_eq!(untyped.entity_type(), None);
    assert!(!kept(&untyped, 0, &f(0)));
    let sorted = SubstateKey::Sorted(([0, 1], vec![1]));
    assert!(!kept(&package, 65, &sorted));
    assert_eq!(super::substate_key_bytes(&sorted), None);
}

#[test]
fn writes_keep_the_substate_as_stored_and_deletions_as_none() {
    let component = node(EntityType::GlobalGenericComponent, 1);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let r = writing(vec![
        (
            component,
            64,
            SubstateKey::Field(0),
            SubstateChangeAction::Update {
                new: vec![1, 2],
                previous: vec![9],
            },
        ),
        (
            component,
            6,
            SubstateKey::Map(vec![5, 6]),
            SubstateChangeAction::Delete { previous: vec![7] },
        ),
        (
            vault,
            64,
            SubstateKey::Field(0),
            SubstateChangeAction::Create { new: vec![3] },
        ),
    ]);
    assert_eq!(
        substate_writes(&r),
        [
            SubstateWrite {
                node: component,
                partition: 64,
                key: vec![0],
                value: Some(vec![1, 2]),
            },
            SubstateWrite {
                node: component,
                partition: 6,
                key: vec![5, 6],
                value: None,
            },
        ]
    );
}

#[test]
fn blueprint_touches_list_creates_then_updates_each_blueprint_once() {
    let package = node(EntityType::GlobalPackage, 1);
    let other = node(EntityType::GlobalPackage, 2);
    let component = node(EntityType::GlobalGenericComponent, 3);
    let m = |b: u8| SubstateKey::Map(vec![b]);
    let create = || SubstateChangeAction::Create { new: vec![1] };
    let update = || SubstateChangeAction::Update {
        previous: vec![1],
        new: vec![2],
    };
    let delete = || SubstateChangeAction::Delete { previous: vec![1] };
    let r = writing(vec![
        // An update met first in the receipt comes after every create.
        (package, 65, m(9), update()),
        (package, 65, m(2), create()),
        (package, 65, m(1), create()),
        (package, 66, m(2), create()),
        // A blueprint first named in a later partition still counts.
        (package, 67, m(3), create()),
        (package, 68, m(1), update()),
        // Deletions, other partitions, fields and other entities are not visited.
        (package, 68, m(7), delete()),
        (package, 64, m(8), create()),
        (package, 69, m(8), create()),
        (package, 65, SubstateKey::Field(0), create()),
        (component, 65, m(8), create()),
        (other, 68, m(5), update()),
    ]);
    assert_eq!(
        super::blueprint_touches(&r),
        vec![
            (package, vec![vec![2], vec![1], vec![3], vec![9]]),
            (other, vec![vec![5]]),
        ]
    );
    assert!(super::blueprint_touches(&receipt(vec![])).is_empty());
}
