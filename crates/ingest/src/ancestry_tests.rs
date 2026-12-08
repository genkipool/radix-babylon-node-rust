use radix_common::prelude::*;
use radixd_ledger_types::SubstateChangeAction;

use super::{Ancestry, AncestryError, Parent};
use crate::tests::{node, receipt};

fn write(
    r: &mut radixd_ledger_types::LedgerTransactionReceipt,
    at: NodeId,
    partition: u8,
    value: Vec<u8>,
) {
    let mut keys = index_map_new();
    keys.insert(
        SubstateKey::Field(0),
        SubstateChangeAction::Create { new: value },
    );
    r.state_changes
        .substate_level_changes
        .by_node_id
        .entry(at)
        .or_insert_with(index_map_new)
        .insert(PartitionNumber(partition), keys);
}

#[test]
fn owned_nodes_get_their_owner_and_vaults_their_resource() {
    let account = node(EntityType::GlobalAccount, 1);
    let store = node(EntityType::InternalKeyValueStore, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let resource = node(EntityType::GlobalFungibleResourceManager, 4);
    let package = node(EntityType::GlobalPackage, 5);
    let mut r = receipt(vec![]);
    write(&mut r, account, 64, scrypto_encode(&(Own(store),)).unwrap());
    write(
        &mut r,
        store,
        64,
        scrypto_encode(&vec![(1u8, Own(vault))]).unwrap(),
    );
    // The vault's type info names its blueprint's package and, as outer object, its resource.
    write(
        &mut r,
        vault,
        0,
        scrypto_encode(&(Reference(package), Some(Reference(resource)))).unwrap(),
    );
    let mut a = Ancestry::default();
    let learned = a.learn_from(&r).unwrap();
    let main = PartitionNumber(64);
    assert_eq!(
        learned.parents,
        vec![
            (
                store,
                Parent {
                    node: account,
                    partition: main
                }
            ),
            (
                vault,
                Parent {
                    node: store,
                    partition: main
                }
            )
        ]
    );
    assert_eq!(learned.resources, vec![(vault, resource)]);
    // Learning the same receipt again teaches nothing new.
    assert_eq!(a.learn_from(&r).unwrap(), crate::Learned::default());
    assert_eq!(
        a.parent(&vault),
        Some(Parent {
            node: store,
            partition: PartitionNumber(64)
        })
    );
    assert_eq!(a.global_root(&vault), Some(account));
    assert_eq!(a.global_root(&account), Some(account));
    assert_eq!(a.resource_of(&vault), Some(resource));
    assert!(!a.is_royalty_vault(&vault));
}

#[test]
fn royalty_vaults_are_told_by_where_they_are_owned_from() {
    let component = node(EntityType::GlobalGenericComponent, 6);
    let package = node(EntityType::GlobalPackage, 7);
    let (v1, v2) = (
        node(EntityType::InternalFungibleVault, 8),
        node(EntityType::InternalFungibleVault, 9),
    );
    let mut r = receipt(vec![]);
    write(&mut r, component, 3, scrypto_encode(&(Own(v1),)).unwrap());
    write(&mut r, package, 64, scrypto_encode(&(Own(v2),)).unwrap());
    let mut a = Ancestry::default();
    a.learn_from(&r).unwrap();
    assert!(a.is_royalty_vault(&v1));
    assert!(a.is_royalty_vault(&v2));
}

#[test]
fn unknown_or_cyclic_owners_give_no_root_and_seeds_never_override() {
    let (x, y) = (
        node(EntityType::InternalGenericComponent, 10),
        node(EntityType::InternalGenericComponent, 11),
    );
    let mut a = Ancestry::default();
    assert_eq!(a.global_root(&x), None);
    a.seed_vault(
        x,
        Parent {
            node: y,
            partition: PartitionNumber(64),
        },
        y,
    );
    a.seed_vault(
        y,
        Parent {
            node: x,
            partition: PartitionNumber(64),
        },
        x,
    );
    assert_eq!(a.global_root(&x), None);
    a.seed_vault(
        x,
        Parent {
            node: x,
            partition: PartitionNumber(1),
        },
        x,
    );
    assert_eq!(a.parent(&x).unwrap().node, y);
}

#[test]
fn a_written_value_that_is_not_sbor_is_an_error() {
    let at = node(EntityType::GlobalAccount, 12);
    let mut r = receipt(vec![]);
    write(&mut r, at, 64, vec![0x00]);
    assert_eq!(
        Ancestry::default().learn_from(&r),
        Err(AncestryError::Undecodable(at))
    );
}
