use super::*;

/// Shapes the node's receipts do not hold (simulated data): what is not an id change is skipped,
/// a key that is not a map key is an error, and an id that leaves one of an owner's vaults
/// before it enters another of them cancels out.
#[test]
fn edge_shapes_of_id_and_data_changes() {
    use radixd_ledger_types::SubstateChangeAction::Update;
    let owner = node(EntityType::GlobalAccount, 80);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 81);
    let (va, vb, idle) = (
        node(EntityType::InternalNonFungibleVault, 82),
        node(EntityType::InternalNonFungibleVault, 83),
        node(EntityType::InternalNonFungibleVault, 84),
    );
    let mut a = Ancestry::default();
    for v in [va, vb, idle] {
        let parent = Parent {
            node: owner,
            partition: PartitionNumber(64),
        };
        a.seed_vault(v, parent, nft);
    }
    let mut r = receipt(vec![]);
    ids(&mut r, va, vec![(3, false), (4, false)]);
    ids(&mut r, vb, vec![(3, true)]);
    let changes = &mut r.state_changes.substate_level_changes.by_node_id;
    // A vault whose id index did not change, and an id index entry updated in place.
    changes.insert(idle, index_map_new());
    let updated = Update {
        new: vec![0x5c, 0x00],
        previous: vec![0x5c, 0x00],
    };
    let five = SubstateKey::Map(scrypto_encode(&NonFungibleLocalId::integer(5)).unwrap());
    changes[&vb][&PartitionNumber(65)].insert(five, updated);
    assert_eq!(
        non_fungible_changes(&r, &a),
        Ok(vec![NonFungibleChange {
            entity: owner,
            resource: nft,
            added: vec![],
            removed: vec![NonFungibleLocalId::integer(4)],
        }])
    );
    let seen: Vec<_> = vault_id_changes(&r)
        .unwrap()
        .into_iter()
        .map(|c| (c.vault, c.deposited))
        .collect();
    assert_eq!(seen, vec![(va, false), (va, false), (vb, true)]);

    // A field key where an id or a data entry belongs.
    let field = |r: &mut radixd_ledger_types::LedgerTransactionReceipt, n: NodeId, new| {
        let mut m = index_map_new();
        m.insert(SubstateKey::Field(0), Create { new });
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .insert(PartitionNumber(65), m);
    };
    let mut bad = receipt(vec![]);
    field(&mut bad, va, vec![0x5c, 0x00]);
    assert_eq!(vault_id_changes(&bad), Err(ChangeError::UndecodableId(va)));
    assert_eq!(
        non_fungible_changes(&bad, &a),
        Err(ChangeError::UndecodableId(va))
    );
    let mut bad = receipt(vec![]);
    field(&mut bad, nft, entry(None, true));
    assert_eq!(
        super::super::burned_ids(&bad),
        Err(ChangeError::UndecodableId(nft))
    );
    assert_eq!(
        super::super::minted_ids(&bad),
        Err(ChangeError::UndecodableId(nft))
    );
}
