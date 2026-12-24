#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{
    ACCOUNT_CLAIMS_PARTITION, LockerClaim, locker_claim, locker_claims, owned_node, referenced_node,
};
use crate::account_rules::tests::stored;
use crate::tests::node;
use radixd_ledger_types::test_support::receipt_with;

fn with(changes: Vec<(NodeId, u8, SubstateKey, SubstateChangeAction)>) -> LedgerTransactionReceipt {
    receipt_with(changes)
}

fn reference(n: &NodeId) -> Vec<u8> {
    scrypto_encode(&Reference(*n)).unwrap()
}

fn own(n: &NodeId) -> Vec<u8> {
    scrypto_encode(&Own(*n)).unwrap()
}

fn create(new: Vec<u8>) -> SubstateChangeAction {
    SubstateChangeAction::Create { new }
}

#[test]
fn owns_and_references_decode_and_nothing_else_does() {
    let kv = node(EntityType::InternalKeyValueStore, 1);
    assert_eq!(owned_node(&own(&kv)), Some(kv));
    assert_eq!(referenced_node(&own(&kv)), None);
    assert_eq!(referenced_node(&reference(&kv)), Some(kv));
    assert_eq!(owned_node(&reference(&kv)), None);
    assert_eq!(owned_node(&scrypto_encode(&5u8).unwrap()), None);
    assert_eq!(owned_node(b"junk"), None);
}

#[test]
fn claims_are_read_from_lockers_partition_in_order_deletions_and_emptied_left_out() {
    let locker = node(EntityType::GlobalAccountLocker, 1);
    let (a, b, c) = (
        node(EntityType::GlobalAccount, 2),
        node(EntityType::GlobalPreallocatedEd25519Account, 3),
        node(EntityType::GlobalAccount, 4),
    );
    let (kv_a, kv_b) = (
        node(EntityType::InternalKeyValueStore, 5),
        node(EntityType::InternalKeyValueStore, 6),
    );
    let not_locker = node(EntityType::GlobalGenericComponent, 7);
    let r = with(vec![
        (
            locker,
            ACCOUNT_CLAIMS_PARTITION,
            SubstateKey::Map(reference(&a)),
            create(stored(Some(own(&kv_a)), false)),
        ),
        (
            locker,
            ACCOUNT_CLAIMS_PARTITION,
            SubstateKey::Map(reference(&b)),
            SubstateChangeAction::Update {
                new: stored(Some(own(&kv_b)), false),
                previous: stored(Some(own(&kv_b)), false),
            },
        ),
        (
            locker,
            ACCOUNT_CLAIMS_PARTITION,
            SubstateKey::Map(reference(&c)),
            SubstateChangeAction::Delete {
                previous: stored(Some(own(&kv_a)), false),
            },
        ),
        (
            locker,
            ACCOUNT_CLAIMS_PARTITION,
            SubstateKey::Map(reference(&node(EntityType::GlobalAccount, 9))),
            create(stored(None, false)),
        ),
        (
            not_locker,
            ACCOUNT_CLAIMS_PARTITION,
            SubstateKey::Map(reference(&a)),
            create(stored(Some(own(&kv_a)), false)),
        ),
    ]);
    assert_eq!(
        locker_claims(&r).unwrap(),
        vec![
            LockerClaim {
                locker,
                account: a,
                store: kv_a
            },
            LockerClaim {
                locker,
                account: b,
                store: kv_b
            },
        ]
    );
    assert_eq!(
        locker_claim(locker, &own(&a), &stored(Some(own(&kv_a)), false)),
        None
    );
}

#[test]
fn a_claims_field_key_is_refused() {
    let locker = node(EntityType::GlobalAccountLocker, 1);
    let r = with(vec![(
        locker,
        ACCOUNT_CLAIMS_PARTITION,
        SubstateKey::Field(0),
        create(vec![0]),
    )]);
    assert!(locker_claims(&r).is_err());
    // A locker whose claims did not change has none to give.
    let r = with(vec![(locker, 0, SubstateKey::Field(0), create(vec![0]))]);
    assert_eq!(locker_claims(&r), Ok(vec![]));
}

#[test]
fn balance_writes_are_vaults_main_field_zero_created_or_updated() {
    let (f, n, gone, other) = (
        node(EntityType::InternalFungibleVault, 1),
        node(EntityType::InternalNonFungibleVault, 2),
        node(EntityType::InternalFungibleVault, 3),
        node(EntityType::InternalFungibleVault, 4),
    );
    let r = with(vec![
        (f, 64, SubstateKey::Field(0), create(vec![1])),
        (
            n,
            64,
            SubstateKey::Field(0),
            SubstateChangeAction::Update {
                new: vec![1],
                previous: vec![0],
            },
        ),
        (
            gone,
            64,
            SubstateKey::Field(0),
            SubstateChangeAction::Delete { previous: vec![0] },
        ),
        // Its type info, and a field that is not the balance.
        (other, 0, SubstateKey::Field(0), create(vec![1])),
        (other, 64, SubstateKey::Field(1), create(vec![1])),
        (
            node(EntityType::GlobalAccount, 5),
            64,
            SubstateKey::Field(0),
            create(vec![1]),
        ),
    ]);
    assert_eq!(crate::vault_balance_writes(&r), vec![f, n]);
    // The one-vault question gives the same answer, vault by vault.
    for (node, _) in &r.state_changes.substate_level_changes.by_node_id {
        let listed = [f, n].contains(node);
        if node.is_internal_vault() {
            assert_eq!(crate::vault_balance_written(&r, node), listed, "{node:?}");
        }
    }
}
