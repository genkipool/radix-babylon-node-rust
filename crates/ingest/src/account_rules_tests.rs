#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::account::ResourcePreference;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{
    AUTHORIZED_DEPOSITORS_PARTITION, RESOURCE_PREFERENCES_PARTITION, account_rule_writes,
    is_account,
};
use crate::MapWrite;
use crate::tests::{node, receipt};

/// A single-versioned entry as the engine stores it: `KeyValueEntrySubstate::V1` holding
/// `V1(value)` (`None`: removed), and its lock.
pub(crate) fn stored(value: Option<Vec<u8>>, locked: bool) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = match value {
        Some(v) => ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![scrypto_decode(&v).unwrap()],
            }],
        },
        None => unit(0),
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(u8::from(locked))],
        }],
    })
    .unwrap()
}

fn writing(changes: Vec<(NodeId, u8, Vec<u8>, SubstateChangeAction)>) -> LedgerTransactionReceipt {
    let mut r = receipt(vec![]);
    for (n, partition, key, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(partition))
            .or_insert_with(index_map_new)
            .insert(SubstateKey::Map(key), change);
    }
    r
}

fn resource(n: u8) -> Vec<u8> {
    let address =
        ResourceAddress::try_from(node(EntityType::GlobalFungibleResourceManager, n).0).unwrap();
    scrypto_encode(&address).unwrap()
}

#[test]
fn creations_updates_and_removals_are_kept_in_order_deletions_left_out() {
    let account = node(EntityType::GlobalAccount, 1);
    let allowed = scrypto_encode(&ResourcePreference::Allowed).unwrap();
    let disallowed = scrypto_encode(&ResourcePreference::Disallowed).unwrap();
    let unit = scrypto_encode(&()).unwrap();
    let r = writing(vec![
        (
            account,
            RESOURCE_PREFERENCES_PARTITION,
            resource(2),
            SubstateChangeAction::Create {
                new: stored(Some(allowed.clone()), false),
            },
        ),
        (
            account,
            RESOURCE_PREFERENCES_PARTITION,
            resource(3),
            SubstateChangeAction::Update {
                new: stored(None, false),
                previous: stored(Some(disallowed), false),
            },
        ),
        (
            account,
            RESOURCE_PREFERENCES_PARTITION,
            resource(4),
            SubstateChangeAction::Delete {
                previous: stored(Some(allowed.clone()), false),
            },
        ),
        (
            account,
            AUTHORIZED_DEPOSITORS_PARTITION,
            resource(5),
            SubstateChangeAction::Create {
                new: stored(Some(unit.clone()), false),
            },
        ),
    ]);
    let writes = account_rule_writes(&r).unwrap();
    let write = |partition, key, value, created| MapWrite {
        node: account,
        partition,
        key,
        value,
        locked: false,
        created,
        delta: 0,
    };
    assert_eq!(
        writes,
        vec![
            write(
                RESOURCE_PREFERENCES_PARTITION,
                resource(2),
                Some(allowed),
                true
            ),
            write(RESOURCE_PREFERENCES_PARTITION, resource(3), None, false),
            write(
                AUTHORIZED_DEPOSITORS_PARTITION,
                resource(5),
                Some(unit),
                true
            ),
        ]
    );
}

#[test]
fn only_accounts_two_collections_count() {
    let component = node(EntityType::GlobalGenericComponent, 1);
    let account = node(EntityType::GlobalPreallocatedSecp256k1Account, 2);
    let create = || SubstateChangeAction::Create {
        new: stored(Some(scrypto_encode(&()).unwrap()), false),
    };
    let r = writing(vec![
        (
            component,
            RESOURCE_PREFERENCES_PARTITION,
            resource(2),
            create(),
        ),
        // The account's vaults (partition 65) are not rules.
        (account, 65, resource(3), create()),
    ]);
    assert!(account_rule_writes(&r).unwrap().is_empty());
    assert!(is_account(&account));
    assert!(is_account(&node(EntityType::GlobalAccount, 3)));
    assert!(is_account(&node(
        EntityType::GlobalPreallocatedEd25519Account,
        3
    )));
    assert!(!is_account(&component));
}

#[test]
fn an_entry_that_is_not_one_is_refused() {
    let account = node(EntityType::GlobalAccount, 1);
    let r = writing(vec![(
        account,
        AUTHORIZED_DEPOSITORS_PARTITION,
        resource(2),
        SubstateChangeAction::Create { new: vec![1, 2, 3] },
    )]);
    assert!(account_rule_writes(&r).is_err());
    // A field key where a resource's entry belongs.
    let mut r = receipt(vec![]);
    let mut entries = index_map_new();
    entries.insert(
        SubstateKey::Field(0),
        SubstateChangeAction::Create {
            new: stored(None, false),
        },
    );
    r.state_changes
        .substate_level_changes
        .by_node_id
        .entry(account)
        .or_insert_with(index_map_new)
        .insert(PartitionNumber(RESOURCE_PREFERENCES_PARTITION), entries);
    assert_eq!(
        account_rule_writes(&r),
        Err(crate::ChangeError::UndecodableId(account))
    );
}
