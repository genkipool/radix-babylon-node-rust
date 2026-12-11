#![allow(clippy::unwrap_used, reason = "test")]

//! Packages' blueprint and code pages: what the indexer keeps for them.

use radix_common::prelude::*;
use radixd_index_store::{Store, Table};
use radixd_ingest::Ancestry;
use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};

use super::tests::{commit, node, substate_receipt};
use crate::stretch_batch;

#[test]
fn each_transaction_s_blueprint_writes_are_kept_in_the_gateway_s_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let package = node(EntityType::GlobalPackage, 1);
    let bp = |name: &str| scrypto_encode(name).unwrap();
    let sv = |n: u8| scrypto_encode(&n).unwrap();
    let new = || Create { new: sv(1) };
    commit(
        &store,
        &[
            (
                10,
                substate_receipt(vec![
                    (package, 65, SubstateKey::Map(bp("B")), new()),
                    (package, 65, SubstateKey::Map(bp("A")), new()),
                    (package, 68, SubstateKey::Map(bp("B")), new()),
                ]),
            ),
            (
                11,
                substate_receipt(vec![(
                    package,
                    67,
                    SubstateKey::Map(bp("A")),
                    Update {
                        previous: sv(1),
                        new: sv(2),
                    },
                )]),
            ),
        ],
    );
    let touch = |v: u64, place: u32| {
        radixd_index_store::package_blueprint_touch_key(package.as_bytes(), v, place)
    };
    assert_eq!(
        store
            .scan_prefix(Table::PackageBlueprintTouch, package.as_bytes())
            .unwrap(),
        [
            (touch(10, 0), bp("B")),
            (touch(10, 1), bp("A")),
            (touch(11, 0), bp("A")),
        ]
    );
}

/// Hashes of `CodeHash` keys, and an original code entry holding `code`.
fn code_key(b: u8) -> SubstateKey {
    SubstateKey::Map(scrypto_encode(&Hash([b; 32])).unwrap())
}

fn code_entry(code: &[u8]) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let code: ScryptoValue = scrypto_decode(&scrypto_encode(&code.to_vec()).unwrap()).unwrap();
    let versioned = ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![code],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![versioned],
                },
                unit(1),
            ],
        }],
    })
    .unwrap()
}

#[test]
fn each_transaction_s_code_writes_and_each_code_once_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let package = node(EntityType::GlobalPackage, 1);
    let other = node(EntityType::GlobalPackage, 2);
    let sv = |n: u8| scrypto_encode(&n).unwrap();
    let vm = || Create { new: sv(1) };
    commit(
        &store,
        &[
            (
                10,
                substate_receipt(vec![
                    (package, 69, code_key(2), vm()),
                    (
                        package,
                        70,
                        code_key(2),
                        Create {
                            new: code_entry(&[2, 2]),
                        },
                    ),
                    (package, 69, code_key(1), vm()),
                    (
                        package,
                        70,
                        code_key(1),
                        Create {
                            new: code_entry(&[1]),
                        },
                    ),
                    (
                        other,
                        70,
                        code_key(1),
                        Create {
                            new: code_entry(&[1]),
                        },
                    ),
                ]),
            ),
            (
                11,
                substate_receipt(vec![
                    (package, 69, code_key(2), Delete { previous: sv(1) }),
                    (package, 70, code_key(2), Delete { previous: sv(1) }),
                ]),
            ),
        ],
    );
    let touch = |n: &NodeId, v: u64, place: u32| {
        radixd_index_store::package_blueprint_touch_key(n.as_bytes(), v, place)
    };
    let hash = |b: u8, deleted: u8| [&[b; 32][..], &[deleted]].concat();
    assert_eq!(
        store.scan_prefix(Table::PackageCodeTouch, &[]).unwrap(),
        [
            (touch(&package, 10, 0), hash(2, 0)),
            (touch(&package, 10, 1), hash(1, 0)),
            (touch(&package, 11, 0), hash(2, 1)),
            (touch(&other, 10, 0), hash(1, 0)),
        ]
    );
    assert_eq!(
        store.scan_prefix(Table::PackageCode, &[]).unwrap(),
        [([1; 32].to_vec(), vec![1]), ([2; 32].to_vec(), vec![2, 2])]
    );
}

#[test]
fn an_original_code_that_does_not_decode_stops_the_stretch() {
    let package = node(EntityType::GlobalPackage, 1);
    let r = substate_receipt(vec![(
        package,
        70,
        code_key(1),
        Create {
            // SBOR, but not an entry.
            new: scrypto_encode(&1u8).unwrap(),
        },
    )]);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let err = stretch_batch(&[(7, r)], &mut Ancestry::default(), Some(&store)).unwrap_err();
    assert!(matches!(err, crate::IndexError::Substate(7, _)), "{err:?}");
}
