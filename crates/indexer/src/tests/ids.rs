use super::*;

#[test]
fn nothing_or_a_hole_is_refused() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut a = Ancestry::default();
    assert_eq!(stretch_batch(&[], &mut a, &store), Err(IndexError::Empty));
    let r = empty_receipt();
    let holes = [(5, r.clone()), (7, r)];
    assert_eq!(
        stretch_batch(&holes, &mut a, &store),
        Err(IndexError::NotConsecutive {
            expected: 6,
            got: 7
        })
    );
}

#[test]
fn an_id_keeps_its_first_place_in_a_vault_when_it_leaves_and_comes_back() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let owner = node(EntityType::GlobalAccount, 1);
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let vault = node(EntityType::InternalNonFungibleVault, 3);
    let mut a = Ancestry::default();
    a.seed_vault(
        vault,
        radixd_ingest::Parent {
            node: owner,
            partition: PartitionNumber(64),
        },
        resource,
    );
    // 10: #7 and #3 arrive, in that order; 11: #7 leaves.
    let first = [
        (10, ids(vault, &[(7, true), (3, true)])),
        (11, ids(vault, &[(7, false)])),
    ];
    store
        .commit(&stretch_batch(&first, &mut a, &store).unwrap())
        .unwrap();
    // 12, another stretch: #7 comes back and #9 arrives.
    let second = [(12, ids(vault, &[(9, true), (7, true)]))];
    store
        .commit(&stretch_batch(&second, &mut a, &store).unwrap())
        .unwrap();
    let id = NonFungibleLocalId::integer;
    assert_eq!(
        order(&store, &vault),
        vec![
            (12, 0, true, id(9)),
            (10, 1, true, id(3)),
            (10, 0, true, id(7)),
        ]
    );
    // An empty index cannot know #7 was seen before.
    let empty_dir = tempfile::tempdir().unwrap();
    let empty = Store::open(empty_dir.path(), false).unwrap();
    let fresh = stretch_batch(&second, &mut a, &empty).unwrap();
    assert!(fresh.puts().iter().any(|(t, k, _)| *t == Table::NfOrder
        && k[30..38] == 12u64.to_be_bytes()
        && k[38..42] == 1u32.to_be_bytes()));
}

#[test]
fn an_id_s_location_is_the_vault_it_last_entered_or_its_burn() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let owner = node(EntityType::GlobalAccount, 1);
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let (v1, v2) = (
        node(EntityType::InternalNonFungibleVault, 3),
        node(EntityType::InternalNonFungibleVault, 4),
    );
    let mut a = Ancestry::default();
    for vault in [v1, v2] {
        a.seed_vault(
            vault,
            radixd_ingest::Parent {
                node: owner,
                partition: PartitionNumber(64),
            },
            resource,
        );
    }
    // 20: #1 and #2 into v1; 21: #1 to v2; 22: #2 leaves v1 and is burned.
    let mut burned = burn(resource, 2);
    burned
        .state_changes
        .substate_level_changes
        .by_node_id
        .extend(
            ids(v1, &[(2, false)])
                .state_changes
                .substate_level_changes
                .by_node_id,
        );
    let mut moved = ids(v2, &[(1, true)]);
    moved
        .state_changes
        .substate_level_changes
        .by_node_id
        .extend(
            ids(v1, &[(1, false)])
                .state_changes
                .substate_level_changes
                .by_node_id,
        );
    let stretch = [
        (20, ids(v1, &[(1, true), (2, true)])),
        (21, moved),
        (22, burned),
    ];
    store
        .commit(&stretch_batch(&stretch, &mut a, &store).unwrap())
        .unwrap();
    let location = |n: u64| {
        let key = [
            resource.as_bytes(),
            &scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()[..],
        ]
        .concat();
        radixd_index_store::decode_nf_location(
            &store.lookup(Table::NfLocation, &key).unwrap().unwrap(),
        )
        .unwrap()
    };
    assert_eq!(location(1), (21, Some(v2.0)));
    assert_eq!(location(2), (22, None));
}

/// Two vaults of one owner swap an id each in one transaction: the owner holds what it held and
/// neither count of ids changes, so only the owner's transaction tells that their ids did.
#[test]
fn ids_swapped_between_an_owner_s_vaults_are_a_transaction_of_the_owner() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let owner = node(EntityType::GlobalGenericComponent, 1);
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let vaults = [3, 4].map(|n| node(EntityType::InternalNonFungibleVault, n));
    let mut a = Ancestry::default();
    for vault in vaults {
        let parent = radixd_ingest::Parent {
            node: owner,
            partition: PartitionNumber(64),
        };
        a.seed_vault(vault, parent, resource);
    }
    let mut swap = ids(vaults[0], &[(1, false), (2, true)]);
    let other = ids(vaults[1], &[(1, true), (2, false)]);
    swap.state_changes
        .substate_level_changes
        .by_node_id
        .extend(other.state_changes.substate_level_changes.by_node_id);
    assert_eq!(
        radixd_ingest::non_fungible_changes(&swap, &a),
        Ok(Vec::new())
    );
    let batch = stretch_batch(&[(10, swap)], &mut a, &store).unwrap();
    store.commit(&batch).unwrap();
    assert_eq!(
        store.scan_prefix(Table::EntityTx, b"").unwrap(),
        [(entity_tx_key(&owner, 10), Vec::new())]
    );
}
