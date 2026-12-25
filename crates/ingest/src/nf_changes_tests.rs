use radix_common::prelude::*;
use radixd_ledger_types::SubstateChangeAction::{Create, Delete};

use super::{NonFungibleChange, non_fungible_changes, vault_id_changes};
use crate::tests::{node, receipt};
use crate::{Ancestry, ChangeError, Parent};

fn ids(
    r: &mut radixd_ledger_types::LedgerTransactionReceipt,
    vault: NodeId,
    changes: Vec<(u64, bool)>,
) {
    let mut keys = index_map_new();
    for (n, created) in changes {
        let key = SubstateKey::Map(scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap());
        let change = if created {
            Create {
                new: vec![0x5c, 0x00],
            }
        } else {
            Delete {
                previous: vec![0x5c, 0x00],
            }
        };
        keys.insert(key, change);
    }
    r.state_changes
        .substate_level_changes
        .by_node_id
        .entry(vault)
        .or_insert_with(index_map_new)
        .insert(PartitionNumber(65), keys);
}

#[test]
fn ids_gained_and_lost_per_owner_and_resource() {
    let (alice, bob) = (
        node(EntityType::GlobalAccount, 40),
        node(EntityType::GlobalAccount, 41),
    );
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 42);
    let (va, vb, vb2) = (
        node(EntityType::InternalNonFungibleVault, 43),
        node(EntityType::InternalNonFungibleVault, 44),
        node(EntityType::InternalNonFungibleVault, 45),
    );
    let mut a = Ancestry::default();
    let main = PartitionNumber(64);
    a.seed_vault(
        va,
        Parent {
            node: alice,
            partition: main,
        },
        nft,
    );
    a.seed_vault(
        vb,
        Parent {
            node: bob,
            partition: main,
        },
        nft,
    );
    a.seed_vault(
        vb2,
        Parent {
            node: bob,
            partition: main,
        },
        nft,
    );
    let mut r = receipt(vec![]);
    ids(&mut r, va, vec![(1, false), (2, false)]);
    ids(&mut r, vb, vec![(1, true), (2, true)]);
    // Bob moves #2# between his own vaults: no change for him.
    ids(&mut r, vb2, vec![(2, false)]);
    let out = non_fungible_changes(&r, &a).unwrap();
    let int = NonFungibleLocalId::integer;
    assert_eq!(
        out,
        vec![
            NonFungibleChange {
                entity: alice,
                resource: nft,
                added: vec![],
                removed: vec![int(1), int(2)]
            },
            NonFungibleChange {
                entity: bob,
                resource: nft,
                added: vec![int(1)],
                removed: vec![]
            },
        ]
    );
}

#[test]
fn an_unknown_vault_or_a_bad_id_key_is_an_error() {
    let vault = node(EntityType::InternalNonFungibleVault, 46);
    let mut r = receipt(vec![]);
    ids(&mut r, vault, vec![(1, true)]);
    assert_eq!(
        non_fungible_changes(&r, &Ancestry::default()),
        Err(ChangeError::UnknownOwner(vault))
    );
    let mut a = Ancestry::default();
    let owner = node(EntityType::GlobalAccount, 47);
    a.seed_vault(
        vault,
        Parent {
            node: owner,
            partition: PartitionNumber(64),
        },
        owner,
    );
    let mut keys = index_map_new();
    keys.insert(SubstateKey::Map(vec![0x5c, 0xff]), Create { new: vec![] });
    r.state_changes
        .substate_level_changes
        .by_node_id
        .get_mut(&vault)
        .unwrap()
        .insert(PartitionNumber(65), keys);
    assert_eq!(
        non_fungible_changes(&r, &a),
        Err(ChangeError::UndecodableId(vault))
    );
}

#[test]
fn vault_id_changes_keep_the_receipt_s_order() {
    let mut r = receipt(vec![]);
    let (v1, v2) = (
        node(EntityType::InternalNonFungibleVault, 60),
        node(EntityType::InternalNonFungibleVault, 61),
    );
    ids(&mut r, v2, vec![(9, true), (2, false)]);
    ids(&mut r, v1, vec![(5, true)]);
    // A fungible vault's map keys are not ids.
    ids(
        &mut r,
        node(EntityType::InternalFungibleVault, 62),
        vec![(1, true)],
    );
    let changes = vault_id_changes(&r).unwrap();
    let seen: Vec<_> = changes
        .iter()
        .map(|c| (c.vault, c.id.clone(), c.deposited))
        .collect();
    assert_eq!(
        seen,
        vec![
            (v2, NonFungibleLocalId::integer(9), true),
            (v2, NonFungibleLocalId::integer(2), false),
            (v1, NonFungibleLocalId::integer(5), true),
        ]
    );
    assert_eq!(
        changes[0].key,
        scrypto_encode(&NonFungibleLocalId::integer(9)).unwrap()
    );
}

/// A key-value entry as the engine stores it, built from plain SBOR values (not the mirror):
/// `V1 { value: Option<_>, lock_status }`, Unlocked = 0, Locked = 1.
fn entry(value: Option<u8>, locked: bool) -> Vec<u8> {
    let option = match value {
        None => ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![],
        },
        Some(v) => ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![ScryptoValue::U8 { value: v }],
        },
    };
    let lock = ScryptoValue::Enum {
        discriminator: u8::from(locked),
        fields: vec![],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, lock],
        }],
    })
    .unwrap()
}

#[test]
fn a_burn_is_an_emptied_and_locked_data_entry_of_a_non_fungible_resource() {
    use radixd_ledger_types::SubstateChangeAction::Update;
    assert!(super::is_burned_entry(&entry(None, true)));
    assert!(!super::is_burned_entry(&entry(None, false)));
    assert!(!super::is_burned_entry(&entry(Some(7), true)));
    assert!(!super::is_burned_entry(&entry(Some(7), false)));

    let resource = node(EntityType::GlobalNonFungibleResourceManager, 70);
    let fungible = node(EntityType::GlobalFungibleResourceManager, 71);
    let key = |n: u64| scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap();
    let mut r = receipt(vec![]);
    let mut data = index_map_new();
    // Burned: updated to a tombstone, and minted and burned at once (created a tombstone).
    data.insert(
        SubstateKey::Map(key(1)),
        Update {
            new: entry(None, true),
            previous: entry(Some(1), false),
        },
    );
    data.insert(
        SubstateKey::Map(key(2)),
        Create {
            new: entry(None, true),
        },
    );
    // Not burned: data changed; a removed entry; a tombstone being deleted.
    data.insert(
        SubstateKey::Map(key(3)),
        Update {
            new: entry(Some(3), false),
            previous: entry(Some(2), false),
        },
    );
    data.insert(
        SubstateKey::Map(key(4)),
        Update {
            new: entry(None, false),
            previous: entry(Some(4), false),
        },
    );
    data.insert(
        SubstateKey::Map(key(5)),
        Delete {
            previous: entry(None, true),
        },
    );
    // Tombstones elsewhere: another partition of the resource, a fungible resource's data.
    let elsewhere = |n: u64| {
        let mut m = index_map_new();
        m.insert(
            SubstateKey::Map(key(n)),
            Create {
                new: entry(None, true),
            },
        );
        m
    };
    for (n, partition, entries) in [
        (resource, 65, data),
        (resource, 64, elsewhere(8)),
        (fungible, 65, elsewhere(9)),
    ] {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .insert(PartitionNumber(partition), entries);
    }
    assert_eq!(
        super::burned_ids(&r),
        Ok(vec![(resource, key(1)), (resource, key(2))])
    );
}

#[test]
fn a_mint_is_a_created_data_entry_of_a_non_fungible_resource_in_the_receipt_s_order() {
    use radixd_ledger_types::SubstateChangeAction::Update;
    let first = node(EntityType::GlobalNonFungibleResourceManager, 70);
    let second = node(EntityType::GlobalNonFungibleResourceManager, 72);
    let fungible = node(EntityType::GlobalFungibleResourceManager, 71);
    let key = |n: u64| scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap();
    let mut r = receipt(vec![]);
    let mut data = index_map_new();
    // Minted, out of id order (the receipt's order is kept), and minted and burned at once.
    data.insert(
        SubstateKey::Map(key(5)),
        Create {
            new: entry(Some(5), false),
        },
    );
    data.insert(
        SubstateKey::Map(key(2)),
        Create {
            new: entry(Some(2), false),
        },
    );
    data.insert(
        SubstateKey::Map(key(9)),
        Create {
            new: entry(None, true),
        },
    );
    // Not mints: data updated, burned, an entry deleted.
    data.insert(
        SubstateKey::Map(key(3)),
        Update {
            new: entry(Some(4), false),
            previous: entry(Some(3), false),
        },
    );
    data.insert(
        SubstateKey::Map(key(4)),
        Update {
            new: entry(None, true),
            previous: entry(Some(4), false),
        },
    );
    data.insert(
        SubstateKey::Map(key(6)),
        Delete {
            previous: entry(Some(6), false),
        },
    );
    let created = |n: u64| {
        let mut m = index_map_new();
        m.insert(
            SubstateKey::Map(key(n)),
            Create {
                new: entry(Some(1), false),
            },
        );
        m
    };
    for (n, partition, entries) in [
        (first, 65, data),
        (first, 64, created(8)),
        (fungible, 65, created(10)),
        (second, 65, created(1)),
    ] {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .insert(PartitionNumber(partition), entries);
    }
    assert_eq!(
        super::minted_ids(&r),
        Ok(vec![
            (first, key(5)),
            (first, key(2)),
            (first, key(9)),
            (second, key(1))
        ])
    );
}

#[path = "nf_changes_edge_tests.rs"]
mod edge;
