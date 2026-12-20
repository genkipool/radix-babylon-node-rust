use super::*;

#[test]
fn kv_entries_keep_their_history_first_sighting_and_the_store_s_count() {
    #![allow(clippy::unwrap_used, reason = "test")]
    use radixd_index_store::{decode_first_seen, decode_kv_entry};
    use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let a = node(EntityType::InternalKeyValueStore, 3);
    let b = node(EntityType::InternalKeyValueStore, 4);
    let key = |n: u8| scrypto_encode(&n).unwrap();
    let e = |v: Option<u8>| kv_entry(v);
    let stretch = |receipts: &[(u64, LedgerTransactionReceipt)]| {
        store
            .commit(&stretch_batch(receipts, &mut Ancestry::default(), &store).unwrap())
            .unwrap();
    };
    stretch(&[
        // 10: a gets keys 1 and 2, b gets 7.
        (
            10,
            kv_receipt(vec![
                (a, 1, Create { new: e(Some(1)) }),
                (b, 7, Create { new: e(Some(7)) }),
                (a, 2, Create { new: e(Some(2)) }),
            ]),
        ),
        // 11: a's key 1 and b's key 7 removed; 12: b's key 7 back, in the same stretch.
        (
            11,
            kv_receipt(vec![
                (
                    a,
                    1,
                    Delete {
                        previous: e(Some(1)),
                    },
                ),
                (
                    b,
                    7,
                    Delete {
                        previous: e(Some(7)),
                    },
                ),
            ]),
        ),
        (12, kv_receipt(vec![(b, 7, Create { new: e(Some(8)) })])),
    ]);
    stretch(&[
        // 13 (another stretch): key 1 back, key 2 emptied: the count stays.
        (
            13,
            kv_receipt(vec![
                (a, 1, Create { new: e(Some(5)) }),
                (
                    a,
                    2,
                    Update {
                        new: e(None),
                        previous: e(Some(2)),
                    },
                ),
            ]),
        ),
    ]);
    let entry = |kv: &NodeId, n: u8, v: u64| {
        store
            .lookup(
                Table::KvEntry,
                &[kv.as_bytes(), &key(n)[..], &v.to_be_bytes()].concat(),
            )
            .unwrap()
            .map(|row| {
                let (value, locked) = decode_kv_entry(&row).unwrap();
                (value.map(<[u8]>::to_vec), locked)
            })
    };
    assert_eq!(entry(&a, 1, 10), Some((Some(vec![0x5c, 0x07, 1]), false)));
    assert_eq!(entry(&a, 1, 11), Some((None, false)));
    assert_eq!(entry(&a, 1, 13), Some((Some(vec![0x5c, 0x07, 5]), false)));
    assert_eq!(entry(&a, 2, 13), Some((None, true)));
    // First sightings: a's key 1 and b's key 7 keep 10 though created again; places count new keys
    // across stores, in the receipt's order (grouped by store).
    let first = |kv: &NodeId, n: u8| {
        decode_first_seen(
            &store
                .lookup(Table::KvKey, &[kv.as_bytes(), &key(n)[..]].concat())
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    };
    assert_eq!(
        [first(&a, 1), first(&b, 7), first(&a, 2)],
        [(10, 0), (10, 2), (10, 1)]
    );
    let order: Vec<Vec<u8>> = store
        .scan_prefix(Table::KvKeyOrder, a.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(
        order,
        [
            first_seen_order_key(a.as_bytes(), 10, 0, &key(1)),
            first_seen_order_key(a.as_bytes(), 10, 1, &key(2)),
        ]
    );
    // Counts: a 2 at 10, 1 at 11, 1 at 13 (+1 -1: no row); b 1, 0, 1.
    let counts = |kv: &NodeId| -> Vec<(u64, u64)> {
        store
            .scan_prefix(Table::KvCount, kv.as_bytes())
            .unwrap()
            .into_iter()
            .map(|(k, v)| {
                (
                    u64::from_be_bytes(k[30..].try_into().unwrap()),
                    u64::from_be_bytes(v.try_into().unwrap()),
                )
            })
            .collect()
    };
    assert_eq!(counts(&a), [(10, 2), (11, 1)]);
    assert_eq!(counts(&b), [(10, 1), (11, 0), (12, 1)]);
}

#[test]
fn a_new_key_value_store_s_types_are_kept() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let sub = |n: u8| {
        GenericSubstitution::Local(ScopedTypeId(
            SchemaHash(Hash([n; 32])),
            LocalTypeId::SchemaLocalIndex(usize::from(n)),
        ))
    };
    let value_of = |s: &GenericSubstitution| {
        scrypto_decode::<ScryptoValue>(&scrypto_encode(s).unwrap()).unwrap()
    };
    // KeyValueStore(KeyValueStoreInfo { { key, value, allow ownership } }).
    let info = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![ScryptoValue::Tuple {
                fields: vec![
                    value_of(&sub(1)),
                    value_of(&sub(2)),
                    ScryptoValue::Bool { value: false },
                ],
            }],
        }],
    })
    .unwrap();
    let mut r = empty_receipt();
    r.state_changes
        .substate_level_changes
        .by_node_id
        .entry(kv)
        .or_insert_with(index_map_new)
        .entry(PartitionNumber(0))
        .or_insert_with(index_map_new)
        .insert(
            SubstateKey::Field(0),
            radixd_ledger_types::SubstateChangeAction::Create { new: info },
        );
    store
        .commit(&stretch_batch(&[(10, r)], &mut Ancestry::default(), &store).unwrap())
        .unwrap();
    assert_eq!(
        store.lookup(Table::KvType, kv.as_bytes()).unwrap(),
        Some(scrypto_encode(&(sub(1), sub(2))).unwrap())
    );
}
