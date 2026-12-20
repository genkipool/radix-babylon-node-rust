#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::{Store, Table, first_seen_value, kv_entry_value, vault_balance_value};
use radixd_ingest::LockerClaim;

use super::{claim_rows, write_lockers};
use crate::SeedReport;
use crate::chunked::Chunked;

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

#[test]
fn each_entry_gets_its_stores_vaults_and_last_touches() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let locker = node(EntityType::GlobalAccountLocker, 1);
    let account = node(EntityType::GlobalAccount, 2);
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let (r1, r2) = (
        node(EntityType::GlobalFungibleResourceManager, 4),
        node(EntityType::GlobalNonFungibleResourceManager, 5),
    );
    let (v1, v2) = (
        node(EntityType::InternalFungibleVault, 6),
        node(EntityType::InternalNonFungibleVault, 7),
    );
    let claim = LockerClaim {
        locker,
        account,
        store: kv,
    };
    let key = |r: &NodeId| scrypto_encode(&Reference(*r)).unwrap();
    let own = |v: &NodeId| scrypto_encode(&Own(*v)).unwrap();
    let mut out = Chunked::new(&store);
    for row in claim_rows(&claim, 100) {
        out.push(row).unwrap();
    }
    for (r, v, first, place, written, balance_at) in [
        (&r1, &v1, 100u64, 0u32, 100u64, 300u64),
        (&r2, &v2, 200, 3, 200, 200),
    ] {
        let store_key = [kv.as_bytes(), &key(r)[..]].concat();
        out.push((
            Table::KvKey,
            store_key.clone(),
            first_seen_value(first, place),
        ))
        .unwrap();
        out.push((
            Table::KvEntry,
            [&store_key[..], &written.to_be_bytes()].concat(),
            kv_entry_value(Some(&own(v)), false),
        ))
        .unwrap();
        out.push((
            Table::VaultBalance,
            v.as_bytes().to_vec(),
            vault_balance_value([0; 24], balance_at),
        ))
        .unwrap();
    }
    // Another store's entry is not the locker's.
    let other = node(EntityType::InternalKeyValueStore, 8);
    out.push((
        Table::KvKey,
        [other.as_bytes(), &key(&r1)[..]].concat(),
        first_seen_value(50, 0),
    ))
    .unwrap();
    out.flush().unwrap();

    let mut report = SeedReport::default();
    write_lockers(&store, &mut report).unwrap();
    assert_eq!(
        (
            report.locker_entries,
            report.locker_vaults,
            report.locker_touches
        ),
        (1, 2, 3)
    );
    let pair = [locker.as_bytes(), account.as_bytes()].concat();
    let vaults: Vec<_> = store.scan_prefix(Table::LockerVault, &pair).unwrap();
    assert_eq!(
        vaults,
        vec![
            (
                [&pair[..], &100u64.to_be_bytes(), &0u32.to_be_bytes()].concat(),
                [r1.as_bytes(), v1.as_bytes()].concat()
            ),
            (
                [&pair[..], &200u64.to_be_bytes(), &3u32.to_be_bytes()].concat(),
                [r2.as_bytes(), v2.as_bytes()].concat()
            ),
        ]
    );
    let touches: Vec<u64> = store
        .scan_prefix(Table::LockerTouch, &pair)
        .unwrap()
        .into_iter()
        .map(|(k, _)| u64::from_be_bytes(k[pair.len()..].try_into().unwrap()))
        .collect();
    assert_eq!(touches, vec![100, 200, 300]);
    for n in [kv, v1, v2] {
        assert_eq!(
            store.lookup(Table::LockerOf, n.as_bytes()).unwrap(),
            Some(pair.clone())
        );
    }
    assert_eq!(
        store.lookup(Table::LockerEntry, &pair).unwrap(),
        Some([&100u64.to_be_bytes()[..], kv.as_bytes()].concat())
    );
}
