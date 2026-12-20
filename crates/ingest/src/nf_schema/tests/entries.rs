use super::*;

#[test]
fn an_entry_s_parts_are_its_payload_and_its_lock() {
    assert_eq!(
        entry_parts(&entry_locked(Some(4), true)),
        Ok((Some(vec![0x5c, 0x07, 4]), true))
    );
    assert_eq!(entry_parts(&entry_locked(None, false)), Ok((None, false)));
    // A lock that is neither, or missing: not an entry.
    let bad_lock = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 0,
                    fields: vec![],
                },
                ScryptoValue::Enum {
                    discriminator: 2,
                    fields: vec![],
                },
            ],
        }],
    })
    .unwrap();
    assert_eq!(entry_parts(&bad_lock), Err(NotAnEntry));
    let lock_with_fields = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 0,
                    fields: vec![],
                },
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![ScryptoValue::U8 { value: 1 }],
                },
            ],
        }],
    })
    .unwrap();
    assert_eq!(entry_parts(&lock_with_fields), Err(NotAnEntry));
    let no_lock = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![],
            }],
        }],
    })
    .unwrap();
    assert_eq!(entry_parts(&no_lock), Err(NotAnEntry));
}

#[test]
fn kv_writes_give_each_entry_s_value_lock_creation_and_count_change() {
    use SubstateChangeAction::{Create, Delete, Update};
    let store = node(EntityType::InternalKeyValueStore, 3);
    let other = node(EntityType::InternalKeyValueStore, 4);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let key = |n: u8| scrypto_encode(&n).unwrap();
    let e = entry_locked;
    let r = writing(vec![
        (
            store,
            64,
            SubstateKey::Map(key(1)),
            Create {
                new: e(Some(1), false),
            },
        ),
        (
            store,
            64,
            SubstateKey::Map(key(2)),
            Create { new: e(None, true) },
        ),
        (
            store,
            64,
            SubstateKey::Map(key(3)),
            Update {
                new: e(Some(3), true),
                previous: e(None, false),
            },
        ),
        (
            store,
            64,
            SubstateKey::Map(key(4)),
            Update {
                new: e(None, false),
                previous: e(Some(4), false),
            },
        ),
        (
            store,
            64,
            SubstateKey::Map(key(5)),
            Update {
                new: e(Some(6), false),
                previous: e(Some(5), false),
            },
        ),
        (
            other,
            64,
            SubstateKey::Map(key(6)),
            Delete {
                previous: e(Some(6), false),
            },
        ),
        (
            other,
            64,
            SubstateKey::Map(key(7)),
            Delete {
                previous: e(None, false),
            },
        ),
        // Another partition, or another kind of node: left out.
        (
            store,
            0,
            SubstateKey::Field(0),
            Create {
                new: e(Some(1), false),
            },
        ),
        (
            nft,
            64,
            SubstateKey::Map(key(8)),
            Create {
                new: e(Some(1), false),
            },
        ),
    ]);
    let w = |store, n, value: Option<u8>, locked, created, delta| MapWrite {
        node: store,
        partition: KV_ENTRIES_PARTITION,
        key: key(n),
        value: value.map(|v| vec![0x5c, 0x07, v]),
        locked,
        created,
        delta,
    };
    assert_eq!(
        kv_writes(&r),
        Ok(vec![
            w(store, 1, Some(1), false, true, 1),
            w(store, 2, None, true, true, 0),
            w(store, 3, Some(3), true, false, 1),
            w(store, 4, None, false, false, -1),
            w(store, 5, Some(6), false, false, 0),
            w(other, 6, None, false, false, -1),
            w(other, 7, None, false, false, 0),
        ])
    );
}

#[test]
fn kv_writes_refuse_what_is_not_an_entry() {
    use SubstateChangeAction::{Create, Delete, Update};
    let store = node(EntityType::InternalKeyValueStore, 3);
    let key = |n: u8| scrypto_encode(&n).unwrap();
    let e = entry_locked;
    let field = writing(vec![(
        store,
        64,
        SubstateKey::Field(0),
        Create {
            new: e(Some(1), false),
        },
    )]);
    assert!(kv_writes(&field).is_err());
    let bad = writing(vec![(
        store,
        64,
        SubstateKey::Map(key(1)),
        Create { new: vec![1] },
    )]);
    assert!(kv_writes(&bad).is_err());
    let bad_previous = writing(vec![(
        store,
        64,
        SubstateKey::Map(key(1)),
        Delete { previous: vec![1] },
    )]);
    assert!(kv_writes(&bad_previous).is_err());
    let bad_update = writing(vec![(
        store,
        64,
        SubstateKey::Map(key(1)),
        Update {
            new: vec![1],
            previous: e(Some(1), false),
        },
    )]);
    assert!(kv_writes(&bad_update).is_err());
}

#[test]
fn kv_type_writes_give_the_types_of_stores_a_transaction_created() {
    use SubstateChangeAction::{Create, Update};
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let key = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([1; 32])),
        LocalTypeId::SchemaLocalIndex(0),
    ));
    let value = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([2; 32])),
        LocalTypeId::SchemaLocalIndex(1),
    ));
    let info = kv_store_info(&key, &value);
    let r = writing(vec![
        (kv, 0, SubstateKey::Field(0), Create { new: info.clone() }),
        // Another node kind, or another field: left out.
        (nft, 0, SubstateKey::Field(0), Create { new: info.clone() }),
    ]);
    assert_eq!(kv_type_writes(&r), vec![(kv, (key.clone(), value.clone()))]);
    let other_field = writing(vec![(
        kv,
        0,
        SubstateKey::Field(1),
        Create { new: info.clone() },
    )]);
    assert_eq!(kv_type_writes(&other_field), vec![]);
    let updated = writing(vec![(
        kv,
        0,
        SubstateKey::Field(0),
        Update {
            new: info.clone(),
            previous: info,
        },
    )]);
    assert_eq!(kv_type_writes(&updated), vec![(kv, (key, value))]);
}
