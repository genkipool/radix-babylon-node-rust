#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::{Store, Table, parent_value};

use super::global_root;

use radixd_ledger_types::test_support::test_node as node;

/// The global root of `of` in a store holding `parents` (child, `parent` row value).
fn root_of(of: &NodeId, parents: &[(NodeId, Vec<u8>)]) -> Option<NodeId> {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let rows: Vec<_> = parents
        .iter()
        .map(|(child, value)| (Table::Parent, child.as_bytes().to_vec(), value.clone()))
        .collect();
    store.seed(&rows).unwrap();
    global_root(&store, of).unwrap()
}

#[test]
fn a_vault_s_root_is_found_through_its_parents() {
    let account = node(EntityType::GlobalAccount, 1);
    let vault = node(EntityType::InternalFungibleVault, 2);
    let inner = node(EntityType::InternalKeyValueStore, 3);
    assert_eq!(root_of(&account, &[]), Some(account));
    let parents = [
        (vault, parent_value(account.as_bytes(), 64)),
        (inner, parent_value(vault.as_bytes(), 9)),
    ];
    assert_eq!(root_of(&inner, &parents), Some(account));
}

#[test]
fn no_root_without_a_parent_row_with_a_short_one_or_in_a_loop() {
    let vault = node(EntityType::InternalFungibleVault, 2);
    let other = node(EntityType::InternalFungibleVault, 4);
    assert_eq!(root_of(&vault, &[]), None);
    assert_eq!(root_of(&vault, &[(vault, vec![1; 30])]), None);
    let looping = [
        (vault, parent_value(other.as_bytes(), 64)),
        (other, parent_value(vault.as_bytes(), 64)),
    ];
    assert_eq!(root_of(&vault, &looping), None);
}
