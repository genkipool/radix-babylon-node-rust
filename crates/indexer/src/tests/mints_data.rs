use super::*;

#[test]
fn mints_are_kept_in_order_with_each_resource_s_running_count() {
    #![allow(clippy::unwrap_used, reason = "test")]
    use radixd_index_store::{decode_first_seen, decode_first_seen_order_key};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let (a, b, c) = (
        node(EntityType::GlobalNonFungibleResourceManager, 2),
        node(EntityType::GlobalNonFungibleResourceManager, 5),
        node(EntityType::GlobalNonFungibleResourceManager, 9),
    );
    let mut ancestry = Ancestry::default();
    // Two stretches, so the second counts on from the store.
    let mut both = mint(a, &[7]);
    both.state_changes.substate_level_changes.by_node_id.extend(
        mint(b, &[1])
            .state_changes
            .substate_level_changes
            .by_node_id,
    );
    for stretch in [
        vec![(10, mint(a, &[3, 1])), (11, both)],
        vec![
            (12, mint(a, &[2])),
            (13, mint(b, &[4, 9])),
            (14, mint(c, &[1])),
        ],
    ] {
        store
            .commit(&stretch_batch(&stretch, &mut ancestry, &store).unwrap())
            .unwrap();
    }
    let order = |resource: NodeId| -> Vec<(u64, u32, u64, u64)> {
        store
            .scan_prefix(Table::NfMintOrder, resource.as_bytes())
            .unwrap()
            .into_iter()
            .map(|(key, value)| {
                let (_, version, place, id) = decode_first_seen_order_key(&key).unwrap();
                let NonFungibleLocalId::Integer(n) = scrypto_decode(id).unwrap() else {
                    unreachable!()
                };
                (
                    version,
                    place,
                    n.value(),
                    u64::from_be_bytes(value.try_into().unwrap()),
                )
            })
            .collect()
    };
    // (version, place in the receipt's mints, id, minted so far).
    assert_eq!(
        order(a),
        [(10, 0, 3, 1), (10, 1, 1, 2), (11, 0, 7, 3), (12, 0, 2, 4)]
    );
    assert_eq!(order(b), [(11, 1, 1, 1), (13, 0, 4, 2), (13, 1, 9, 3)]);
    // A resource's first mint counts from nothing, whatever resource precedes it.
    assert_eq!(order(c), [(14, 0, 1, 1)]);
    let minted_at = |resource: NodeId, n: u64| {
        let key = [
            resource.as_bytes(),
            &scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()[..],
        ]
        .concat();
        decode_first_seen(&store.lookup(Table::NfMint, &key).unwrap().unwrap()).unwrap()
    };
    assert_eq!(minted_at(a, 1), (10, 1));
    assert_eq!(minted_at(b, 1), (11, 1));
    assert_eq!(minted_at(b, 9), (13, 1));
}

#[test]
fn data_writes_and_schemas_are_kept_by_version() {
    #![allow(clippy::unwrap_used, reason = "test")]
    use radixd_index_store::{decode_nf_data, map_entry_key};
    use radixd_ledger_types::SubstateChangeAction::{Create, Update};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let id = scrypto_encode(&NonFungibleLocalId::integer(1)).unwrap();
    let entry = kv_entry;
    let writing = |change| {
        let mut r = empty_receipt();
        let mut keys = index_map_new();
        keys.insert(SubstateKey::Map(id.clone()), change);
        let mut parts = index_map_new();
        parts.insert(PartitionNumber(65), keys);
        r.state_changes
            .substate_level_changes
            .by_node_id
            .insert(nft, parts);
        r
    };
    let hash = SchemaHash(Hash([5; 32]));
    let mut minted = writing(Create {
        new: entry(Some(7)),
    });
    let mut schemas = index_map_new();
    schemas.insert(
        SubstateKey::Map(scrypto_encode(&hash).unwrap()),
        Create {
            new: entry(Some(3)),
        },
    );
    minted
        .state_changes
        .substate_level_changes
        .by_node_id
        .get_mut(&nft)
        .unwrap()
        .insert(PartitionNumber(1), schemas);
    let burned = writing(Update {
        new: entry(None),
        previous: entry(Some(7)),
    });
    // The same receipt names a blueprint's type and the resource's data type.
    let package = node(EntityType::GlobalPackage, 4);
    let ticket = ScopedTypeId(hash, LocalTypeId::SchemaLocalIndex(2));
    let data_type = GenericSubstitution::Local(ticket);
    add_types(&mut minted, (nft, package), ticket, data_type.clone());
    store
        .commit(
            &stretch_batch(
                &[(10, minted), (11, burned)],
                &mut Ancestry::default(),
                &store,
            )
            .unwrap(),
        )
        .unwrap();
    let data = |v| {
        store
            .lookup(Table::NfData, &map_entry_key(nft.as_bytes(), &id, v))
            .unwrap()
    };
    assert_eq!(
        data(10).as_deref().and_then(decode_nf_data),
        Some(Some(&[0x5c, 0x07, 7][..]))
    );
    assert_eq!(data(11).as_deref().and_then(decode_nf_data), Some(None));
    assert_eq!(
        store
            .lookup(Table::Schema, &[nft.as_bytes(), &hash.0.0[..]].concat())
            .unwrap(),
        Some(vec![0x5c, 0x07, 3])
    );
    assert_eq!(
        store
            .lookup(
                Table::BlueprintType,
                &blueprint_type_key(package.as_bytes(), "Shop", "Ticket")
            )
            .unwrap(),
        Some([&hash.0.0[..], &scrypto_encode(&ticket.1).unwrap()].concat())
    );
    assert_eq!(
        store.lookup(Table::NfDataType, nft.as_bytes()).unwrap(),
        Some(scrypto_encode(&data_type).unwrap())
    );
    assert_eq!(
        store.lookup(Table::NfIdType, nft.as_bytes()).unwrap(),
        Some(scrypto_encode(&NonFungibleIdType::Bytes).unwrap())
    );
}
