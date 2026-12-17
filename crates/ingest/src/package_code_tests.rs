#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use super::{CodeTouch, code_touches, original_code, original_codes, vm_type_name};
use crate::tests::{node, receipt};

fn writing(
    changes: Vec<(NodeId, u8, SubstateKey, SubstateChangeAction)>,
) -> LedgerTransactionReceipt {
    let mut r = receipt(vec![]);
    for (n, partition, key, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(n)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(partition))
            .or_insert_with(index_map_new)
            .insert(key, change);
    }
    r
}

/// A code hash's key, as the node keys partitions 69 and 70 (`CodeHash` SBOR).
fn key(b: u8) -> SubstateKey {
    SubstateKey::Map(scrypto_encode(&Hash([b; 32])).unwrap())
}

/// An entry substate holding a versioned value `inner` (`None`: empty).
fn entry(inner: Option<ScryptoValue>) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = match inner {
        Some(v) => ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![v],
            }],
        },
        None => unit(0),
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(0)],
        }],
    })
    .unwrap()
}

fn code_entry(code: &[u8]) -> Vec<u8> {
    entry(Some(
        scrypto_decode(&scrypto_encode(&code.to_vec()).unwrap()).unwrap(),
    ))
}

fn vm_entry(discriminator: u8) -> Vec<u8> {
    let vm = ScryptoValue::Enum {
        discriminator,
        fields: vec![],
    };
    entry(Some(vm))
}

#[test]
fn code_touches_list_creates_then_updates_then_deletes_each_hash_once() {
    let package = node(EntityType::GlobalPackage, 1);
    let other = node(EntityType::GlobalPackage, 2);
    let component = node(EntityType::GlobalGenericComponent, 3);
    let create = || SubstateChangeAction::Create { new: vec![1] };
    let update = || SubstateChangeAction::Update {
        previous: vec![1],
        new: vec![2],
    };
    let delete = || SubstateChangeAction::Delete { previous: vec![1] };
    let t = |b: u8, deleted| CodeTouch {
        hash: [b; 32],
        deleted,
    };
    let r = writing(vec![
        // An update and a deletion met first come after every create.
        (package, 69, key(9), update()),
        (package, 69, key(8), delete()),
        (package, 69, key(2), create()),
        (package, 70, key(1), create()),
        // The same hash in the other partition is named once.
        (package, 70, key(2), create()),
        (package, 70, key(8), delete()),
        // Other partitions, fields, bad keys and other entities are not visited.
        (package, 68, key(5), create()),
        (package, 71, key(5), create()),
        (package, 69, SubstateKey::Field(0), create()),
        (package, 69, SubstateKey::Map(vec![1, 2]), create()),
        (component, 69, key(5), create()),
        (other, 70, key(4), update()),
    ]);
    assert_eq!(
        code_touches(&r),
        vec![
            (
                package,
                vec![t(2, false), t(1, false), t(9, false), t(8, true)]
            ),
            (other, vec![t(4, false)]),
        ]
    );
    assert!(code_touches(&receipt(vec![])).is_empty());
}

#[test]
fn entries_give_the_code_and_the_vm_type() {
    assert_eq!(
        original_code(&code_entry(&[1, 2, 3])).unwrap(),
        Some(vec![1, 2, 3])
    );
    assert_eq!(original_code(&entry(None)).unwrap(), None);
    assert!(original_code(&[1, 2]).is_err());
    assert_eq!(vm_type_name(&vm_entry(0)).unwrap(), Some("Native"));
    assert_eq!(vm_type_name(&vm_entry(1)).unwrap(), Some("ScryptoV1"));
    assert_eq!(vm_type_name(&entry(None)).unwrap(), None);
    assert!(vm_type_name(&vm_entry(2)).is_err());

    let package = node(EntityType::GlobalPackage, 1);
    let r = writing(vec![
        (
            package,
            70,
            key(1),
            SubstateChangeAction::Create {
                new: code_entry(&[7]),
            },
        ),
        (
            package,
            69,
            key(1),
            SubstateChangeAction::Create { new: vm_entry(1) },
        ),
        (
            package,
            70,
            key(2),
            SubstateChangeAction::Delete {
                previous: code_entry(&[8]),
            },
        ),
    ]);
    assert_eq!(original_codes(&r).unwrap(), vec![([1; 32], vec![7])]);

    // Simulated shapes: a key that is no code hash and an emptied entry give no code, and a
    // payload that is not versioned is not an entry.
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let unversioned = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![ScryptoValue::U8 { value: 1 }],
                },
                unit(0),
            ],
        }],
    })
    .unwrap();
    assert!(original_code(&unversioned).is_err());
    let r = writing(vec![
        (
            package,
            70,
            SubstateKey::Map(vec![0x5c, 0x07, 1]),
            SubstateChangeAction::Create {
                new: code_entry(&[9]),
            },
        ),
        (
            package,
            70,
            key(3),
            SubstateChangeAction::Update {
                new: entry(None),
                previous: code_entry(&[3]),
            },
        ),
    ]);
    assert_eq!(original_codes(&r).unwrap(), vec![]);
}

/// Mainnet's genesis: every package it creates has its code named, with a VM type and an
/// original code whose hash is the key's.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn genesis_codes_are_keyed_by_their_hash() {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let page = radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30).unwrap();
    let (mut packages, mut codes, mut natives) = (0, 0, 0);
    for t in &page.transactions {
        let r = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
        let touched = code_touches(&r);
        let written = original_codes(&r).unwrap();
        for (hash, code) in &written {
            assert_eq!(
                radix_common::crypto::hash(code).0,
                *hash,
                "version {}",
                t.state_version
            );
            assert!(
                touched
                    .iter()
                    .any(|(_, ts)| ts.iter().any(|x| x.hash == *hash))
            );
        }
        for (package, ts) in &touched {
            packages += 1;
            for touch in ts {
                assert!(!touch.deleted);
                codes += 1;
                let vm = r.state_changes.substate_level_changes.by_node_id[package]
                    [&PartitionNumber(69)]
                    .iter()
                    .find_map(|(k, c)| match (k, c) {
                        (SubstateKey::Map(k), SubstateChangeAction::Create { new })
                            if super::code_hash_of_key(k) == Some(touch.hash) =>
                        {
                            Some(vm_type_name(new).unwrap().unwrap())
                        }
                        _ => None,
                    })
                    .unwrap();
                natives += usize::from(vm == "Native");
            }
        }
    }
    assert!(
        packages > 0 && codes >= packages,
        "{packages} packages, {codes} codes"
    );
    eprintln!("genesis: {packages} packages, {codes} codes ({natives} native)");
}
