#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::{Batch, Store, Table};
use radixd_ingest::{ACCOUNT_CLAIMS_PARTITION, KV_ENTRIES_PARTITION, kv_writes};
use radixd_ledger_types::SubstateChangeAction::{Create, Update};
use radixd_ledger_types::{
    ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    LedgerTransactionReceipt, SubstateChangeAction,
};

use super::{Lockers, index_lockers};

/// Indexes one stretch's lockers alone (what it learns kept to the stretch), and commits it.
fn stretch(store: &Store, receipts: &[(u64, LedgerTransactionReceipt)]) {
    let mut batch = Batch::new(receipts[0].0, receipts[receipts.len() - 1].0);
    let mut seen = Lockers::default();
    for (v, r) in receipts {
        let kv = kv_writes(r).unwrap();
        index_lockers(&mut batch, (*v, r), &kv, Some(store), &mut seen).unwrap();
    }
    store.commit(&batch).unwrap();
}

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

/// A key-value entry as the engine stores it: `KeyValueEntrySubstate::V1` holding `value`
/// (`versioned`: wrapped in `V1`, as a blueprint's collection stores it), unlocked.
fn entry(value: &[u8], versioned: bool) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let mut inner: ScryptoValue = scrypto_decode(value).unwrap();
    if versioned {
        inner = ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![inner],
        };
    }
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![inner],
                },
                unit(0),
            ],
        }],
    })
    .unwrap()
}

fn reference(n: &NodeId) -> Vec<u8> {
    scrypto_encode(&Reference(*n)).unwrap()
}

fn own(n: &NodeId) -> Vec<u8> {
    scrypto_encode(&Own(*n)).unwrap()
}

type Change = (NodeId, u8, SubstateKey, SubstateChangeAction);

fn receipt(changes: Vec<Change>) -> LedgerTransactionReceipt {
    let mut r = LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: vec![],
    };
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

fn claim(locker: NodeId, account: NodeId, kv: NodeId) -> Change {
    (
        locker,
        ACCOUNT_CLAIMS_PARTITION,
        SubstateKey::Map(reference(&account)),
        Create {
            new: entry(&own(&kv), true),
        },
    )
}

fn vault_in(kv: NodeId, resource: NodeId, vault: NodeId) -> Change {
    (
        kv,
        KV_ENTRIES_PARTITION,
        SubstateKey::Map(reference(&resource)),
        Create {
            new: entry(&own(&vault), false),
        },
    )
}

fn balance(vault: NodeId) -> Change {
    (
        vault,
        64,
        SubstateKey::Field(0),
        Update {
            new: vec![1],
            previous: vec![0],
        },
    )
}

fn pair(locker: &NodeId, account: &NodeId) -> Vec<u8> {
    [locker.as_bytes(), account.as_bytes()].concat()
}

fn rows(store: &Store, table: Table, prefix: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    store.scan_prefix(table, prefix).unwrap()
}

#[test]
fn entries_vaults_and_touches_across_stretches() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let locker = node(EntityType::GlobalAccountLocker, 1);
    let account = node(EntityType::GlobalAccount, 2);
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let (xrd, nft) = (
        node(EntityType::GlobalFungibleResourceManager, 4),
        node(EntityType::GlobalNonFungibleResourceManager, 5),
    );
    let (v1, v2) = (
        node(EntityType::InternalFungibleVault, 6),
        node(EntityType::InternalNonFungibleVault, 7),
    );
    let other_kv = node(EntityType::InternalKeyValueStore, 8);
    let other_vault = node(EntityType::InternalFungibleVault, 9);
    // The store's entry comes before the claim in the receipt: still the locker's.
    let first = [(
        10,
        receipt(vec![
            vault_in(kv, xrd, v1),
            balance(v1),
            claim(locker, account, kv),
            vault_in(other_kv, xrd, other_vault),
        ]),
    )];
    stretch(&store, &first);
    // A later stretch: a second vault, then a balance change alone, a claim rewritten, and a
    // balance change of a vault of no locker.
    let later = [
        (11, receipt(vec![vault_in(kv, nft, v2), balance(v2)])),
        (12, receipt(vec![balance(other_vault)])),
        (
            13,
            receipt(vec![balance(v1), claim(locker, account, other_kv)]),
        ),
    ];
    stretch(&store, &later);

    let key = pair(&locker, &account);
    assert_eq!(
        rows(&store, Table::LockerEntry, &key),
        vec![(
            key.clone(),
            [&10u64.to_be_bytes()[..], kv.as_bytes()].concat()
        )]
    );
    assert_eq!(
        rows(&store, Table::LockerVault, &key),
        vec![
            (
                [&key[..], &10u64.to_be_bytes(), &0u32.to_be_bytes()].concat(),
                [xrd.as_bytes(), v1.as_bytes()].concat()
            ),
            (
                [&key[..], &11u64.to_be_bytes(), &0u32.to_be_bytes()].concat(),
                [nft.as_bytes(), v2.as_bytes()].concat()
            ),
        ]
    );
    let touches: Vec<u64> = rows(&store, Table::LockerTouch, &key)
        .into_iter()
        .map(|(k, _)| u64::from_be_bytes(k[key.len()..].try_into().unwrap()))
        .collect();
    assert_eq!(touches, vec![10, 11, 13]);
    for n in [kv, v1, v2] {
        assert_eq!(
            store.lookup(Table::LockerOf, n.as_bytes()).unwrap(),
            Some(key.clone())
        );
    }
    // The rewritten claim names another store: that store is now taken as the entry's too
    // (as the Gateway annotates it), but the vault written before it is not.
    assert_eq!(
        store
            .lookup(Table::LockerOf, other_vault.as_bytes())
            .unwrap(),
        None
    );
}

#[test]
fn several_vaults_in_one_transaction_keep_the_receipts_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let locker = node(EntityType::GlobalAccountLocker, 1);
    let account = node(EntityType::GlobalPreallocatedSecp256k1Account, 2);
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let r = node(EntityType::GlobalFungibleResourceManager, 4);
    let s = node(EntityType::GlobalFungibleResourceManager, 5);
    let (va, vb) = (
        node(EntityType::InternalFungibleVault, 6),
        node(EntityType::InternalFungibleVault, 7),
    );
    let one = [(
        20,
        receipt(vec![
            claim(locker, account, kv),
            vault_in(kv, s, vb),
            vault_in(kv, r, va),
        ]),
    )];
    stretch(&store, &one);
    let key = pair(&locker, &account);
    let vaults: Vec<Vec<u8>> = rows(&store, Table::LockerVault, &key)
        .into_iter()
        .map(|(_, v)| v)
        .collect();
    assert_eq!(
        vaults,
        vec![
            [s.as_bytes(), vb.as_bytes()].concat(),
            [r.as_bytes(), va.as_bytes()].concat()
        ]
    );
    assert_eq!(rows(&store, Table::LockerTouch, &key).len(), 1);
}
