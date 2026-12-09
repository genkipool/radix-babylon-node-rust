#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{SubstateWrite, kept, substate_writes};
use crate::tests::{node, receipt};

fn writing(
    changes: Vec<(NodeId, u8, SubstateKey, SubstateChangeAction)>,
) -> LedgerTransactionReceipt {
    let mut r = receipt(vec![]);
    for (n, partition, key, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(partition))
            .or_insert_with(index_map_new)
            .insert(key, change);
    }
    r
}

#[test]
fn only_the_details_substates_of_global_entities_are_kept() {
    let component = node(EntityType::GlobalGenericComponent, 1);
    let package = node(EntityType::GlobalPackage, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let consensus = node(EntityType::GlobalConsensusManager, 4);
    let account = node(EntityType::GlobalAccount, 5);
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
        (consensus, 64, f(0), false),
    ] {
        assert_eq!(kept(&n, p, &k), keep, "{n:?} {p} {k:?}");
    }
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
