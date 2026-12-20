#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::object_modules::metadata::MetadataValue;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{
    METADATA_PARTITION, global_entities_created, metadata_entry, metadata_key_name,
    metadata_writes, unversioned,
};
use crate::tests::{node, receipt};
use crate::{MapWrite, NotAnEntry};

/// A metadata entry substate as the engine stores it: `KeyValueEntrySubstate::V1` holding
/// `VersionedMetadataEntry::V1(value)` (`None`: removed), and its lock.
fn stored(value: Option<&MetadataValue>, locked: bool) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = match value {
        Some(v) => ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![scrypto_decode(&scrypto_encode(v).unwrap()).unwrap()],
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

fn key(name: &str) -> Vec<u8> {
    scrypto_encode(name).unwrap()
}

fn writing(changes: Vec<(NodeId, u8, &str, SubstateChangeAction)>) -> LedgerTransactionReceipt {
    let mut r = receipt(vec![]);
    for (n, partition, name, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(partition))
            .or_insert_with(index_map_new)
            .insert(SubstateKey::Map(key(name)), change);
    }
    r
}

#[test]
fn a_stored_entry_reads_as_its_metadata_value_without_the_version() {
    let value = MetadataValue::String("Radix".into());
    let raw = scrypto_encode(&value).unwrap();
    assert_eq!(
        metadata_entry(&stored(Some(&value), true)),
        Ok((Some(raw.clone()), true))
    );
    assert_eq!(metadata_entry(&stored(None, false)), Ok((None, false)));
    // The version wrapper: variant 0 with one field; anything else is not a metadata entry.
    let wrapped = |d: u8, n: usize| {
        scrypto_encode(&ScryptoValue::Enum {
            discriminator: d,
            fields: vec![ScryptoValue::U8 { value: 1 }; n],
        })
        .unwrap()
    };
    assert_eq!(unversioned(&wrapped(0, 1)), Ok(vec![0x5c, 0x07, 1]));
    assert_eq!(unversioned(&wrapped(1, 1)), Err(NotAnEntry));
    assert_eq!(unversioned(&wrapped(0, 2)), Err(NotAnEntry));
    assert_eq!(unversioned(&wrapped(0, 0)), Err(NotAnEntry));
    assert_eq!(unversioned(&raw[..raw.len() - 1]), Err(NotAnEntry));
    assert_eq!(metadata_key_name(&key("name")), Some("name".into()));
    assert_eq!(metadata_key_name(&[0x5c, 0x07, 1]), None);
}

#[test]
fn metadata_writes_follow_the_gateway_s_processor() {
    use SubstateChangeAction::{Create, Delete, Update};
    let account = node(EntityType::GlobalAccount, 1);
    let pool = node(EntityType::GlobalOneResourcePool, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let name = MetadataValue::String("n".into());
    let tag = MetadataValue::U8(1);
    let raw = |v: &MetadataValue| scrypto_encode(v).unwrap();
    let r = writing(vec![
        // A new entry, a new entry created removed, a removal, an update holding a value, a
        // value put back into a removed entry.
        (
            account,
            METADATA_PARTITION,
            "name",
            Create {
                new: stored(Some(&name), false),
            },
        ),
        (
            account,
            METADATA_PARTITION,
            "gone",
            Create {
                new: stored(None, false),
            },
        ),
        (
            pool,
            METADATA_PARTITION,
            "name",
            Update {
                new: stored(None, true),
                previous: stored(Some(&name), false),
            },
        ),
        (
            pool,
            METADATA_PARTITION,
            "tag",
            Update {
                new: stored(Some(&tag), true),
                previous: stored(Some(&name), false),
            },
        ),
        (
            pool,
            METADATA_PARTITION,
            "back",
            Update {
                new: stored(Some(&tag), false),
                previous: stored(None, false),
            },
        ),
        // Not metadata writes: a substate deleted outright, another partition, an internal
        // node.
        (
            pool,
            METADATA_PARTITION,
            "deleted",
            Delete {
                previous: stored(Some(&name), false),
            },
        ),
        (
            pool,
            64,
            "main",
            Create {
                new: stored(Some(&name), false),
            },
        ),
        (
            vault,
            METADATA_PARTITION,
            "x",
            Create {
                new: stored(Some(&name), false),
            },
        ),
    ]);
    let write =
        |entity, name: &str, value: Option<&MetadataValue>, locked, created, delta| MapWrite {
            node: entity,
            partition: METADATA_PARTITION,
            key: key(name),
            value: value.map(raw),
            locked,
            created,
            delta,
        };
    assert_eq!(
        metadata_writes(&r).unwrap(),
        vec![
            write(account, "name", Some(&name), false, true, 1),
            write(account, "gone", None, false, true, 0),
            write(pool, "name", None, true, false, -1),
            write(pool, "tag", Some(&tag), true, false, 0),
            write(pool, "back", Some(&tag), false, false, 1),
        ]
    );
}

#[test]
fn metadata_writes_refuse_what_is_not_an_entry() {
    use SubstateChangeAction::{Create, Update};
    let account = node(EntityType::GlobalAccount, 1);
    let bad_new = writing(vec![(
        account,
        METADATA_PARTITION,
        "a",
        Create { new: vec![1, 2] },
    )]);
    assert!(metadata_writes(&bad_new).is_err());
    let bad_previous = writing(vec![(
        account,
        METADATA_PARTITION,
        "a",
        Update {
            new: stored(None, false),
            previous: vec![1, 2],
        },
    )]);
    assert!(metadata_writes(&bad_previous).is_err());
    let mut field_key = receipt(vec![]);
    field_key
        .state_changes
        .substate_level_changes
        .by_node_id
        .entry(account)
        .or_insert_with(index_map_new)
        .entry(PartitionNumber(METADATA_PARTITION))
        .or_insert_with(index_map_new)
        .insert(
            SubstateKey::Field(0),
            Create {
                new: stored(None, false),
            },
        );
    assert!(metadata_writes(&field_key).is_err());
}

#[test]
fn global_entities_created_are_those_whose_type_info_a_receipt_creates() {
    use SubstateChangeAction::{Create, Update};
    let account = node(EntityType::GlobalAccount, 1);
    let pool = node(EntityType::GlobalOneResourcePool, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let component = node(EntityType::GlobalGenericComponent, 4);
    let mut r = receipt(vec![]);
    let mut put = |n: NodeId, partition: u8, field: u8, change: SubstateChangeAction| {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(partition))
            .or_insert_with(index_map_new)
            .insert(SubstateKey::Field(field), change);
    };
    put(pool, 0, 0, Create { new: vec![1] });
    // Not creations: an internal node, an updated TypeInfo, another field or partition.
    put(vault, 0, 0, Create { new: vec![1] });
    put(
        component,
        0,
        0,
        Update {
            new: vec![1],
            previous: vec![0],
        },
    );
    put(component, 64, 0, Create { new: vec![1] });
    put(component, 0, 1, Create { new: vec![1] });
    put(account, 0, 0, Create { new: vec![1] });
    assert_eq!(global_entities_created(&r), [pool, account]);
}
