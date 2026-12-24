#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::account::ResourcePreference;
use radixd_index_store::{
    Rows, Store, Table, decode_first_seen, decode_first_seen_order_key, decode_kv_entry,
};
use radixd_ingest::{AUTHORIZED_DEPOSITORS_PARTITION, Ancestry, RESOURCE_PREFERENCES_PARTITION};
use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::stretch_batch;

use radixd_ledger_types::test_support::receipt_with;
use radixd_ledger_types::test_support::test_node as node;

fn resource(n: u8) -> Vec<u8> {
    let address =
        ResourceAddress::try_from(node(EntityType::GlobalFungibleResourceManager, n).0).unwrap();
    scrypto_encode(&address).unwrap()
}

/// A single-versioned entry as the engine stores it (`None`: removed), unlocked.
fn stored(value: Option<&[u8]>) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = value.map_or(unit(0), |v| ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![scrypto_decode(v).unwrap()],
        }],
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(0)],
        }],
    })
    .unwrap()
}

type Change = (NodeId, u8, Vec<u8>, SubstateChangeAction);

fn receipt(changes: Vec<Change>) -> LedgerTransactionReceipt {
    receipt_with(
        changes
            .into_iter()
            .map(|(account, partition, key, change)| {
                (account, partition, SubstateKey::Map(key), change)
            }),
    )
}

/// The account's order rows, newest first: (version, place, key).
fn order(store: &Store, table: Table, account: &NodeId) -> Vec<(u64, u32, Vec<u8>)> {
    store
        .scan_prefix_rev(table, account.as_bytes(), None, 100)
        .unwrap()
        .into_iter()
        .map(|(k, _)| {
            let (_, version, place, key) = decode_first_seen_order_key(&k).unwrap();
            (version, place, key.to_vec())
        })
        .collect()
}

#[test]
fn every_write_is_ordered_kept_with_its_entry_and_dated() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let account = node(EntityType::GlobalAccount, 1);
    let allowed = scrypto_encode(&ResourcePreference::Allowed).unwrap();
    let disallowed = scrypto_encode(&ResourcePreference::Disallowed).unwrap();
    let unit = scrypto_encode(&()).unwrap();
    let pref = RESOURCE_PREFERENCES_PARTITION;
    let receipts = [
        (
            10,
            receipt(vec![
                (
                    account,
                    pref,
                    resource(2),
                    Create {
                        new: stored(Some(&allowed)),
                    },
                ),
                (
                    account,
                    pref,
                    resource(3),
                    Create {
                        new: stored(Some(&allowed)),
                    },
                ),
                (
                    account,
                    AUTHORIZED_DEPOSITORS_PARTITION,
                    resource(4),
                    Create {
                        new: stored(Some(&unit)),
                    },
                ),
            ]),
        ),
        (
            11,
            receipt(vec![
                (
                    account,
                    pref,
                    resource(2),
                    Update {
                        new: stored(Some(&disallowed)),
                        previous: stored(Some(&allowed)),
                    },
                ),
                (
                    account,
                    pref,
                    resource(3),
                    Update {
                        new: stored(None),
                        previous: stored(Some(&allowed)),
                    },
                ),
                // A substate deleted outright is not a write the Gateway sees.
                (
                    account,
                    AUTHORIZED_DEPOSITORS_PARTITION,
                    resource(4),
                    Delete {
                        previous: stored(Some(&unit)),
                    },
                ),
            ]),
        ),
    ];
    store
        .commit(&stretch_batch(&receipts, &mut Ancestry::default(), &store).unwrap())
        .unwrap();
    assert_eq!(
        order(&store, Table::ResourcePreferenceOrder, &account),
        vec![
            (11, 1, resource(3)),
            (11, 0, resource(2)),
            (10, 1, resource(3)),
            (10, 0, resource(2)),
        ]
    );
    assert_eq!(
        order(&store, Table::AuthorizedDepositorOrder, &account),
        vec![(10, 2, resource(4))]
    );
    let last = |table, key: Vec<u8>| {
        let row = store
            .lookup(table, &[account.as_bytes(), &key[..]].concat())
            .unwrap()
            .unwrap();
        decode_first_seen(&row).unwrap()
    };
    assert_eq!(last(Table::ResourcePreference, resource(2)), (11, 0));
    assert_eq!(last(Table::AuthorizedDepositor, resource(4)), (10, 2));
    let entry = |key: Vec<u8>, version: u64| {
        let row = store
            .lookup(
                Table::ResourcePreferenceEntry,
                &[account.as_bytes(), &key[..], &version.to_be_bytes()].concat(),
            )
            .unwrap()
            .unwrap();
        decode_kv_entry(&row)
            .map(|(v, l)| (v.map(<[u8]>::to_vec), l))
            .unwrap()
    };
    assert_eq!(entry(resource(2), 11), (Some(disallowed), false));
    assert_eq!(entry(resource(3), 11), (None, false));
    assert_eq!(entry(resource(3), 10), (Some(allowed), false));
}
