#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

use radixd_index_store::{Batch, Store, Table};
use radixd_ledger_types::RoundInfo;

use radixd_index_store::vault_history_key;

use super::{history_to_prune, round_at, round_row, rounds_known_from, rounds_to_prune};

fn round(n: u64) -> RoundInfo {
    RoundInfo {
        epoch: 1,
        round: n,
        proposer_timestamp_ms: i64::try_from(n).unwrap() * 1000,
    }
}

/// A store with round updates at versions 10, 20, 30 and 40.
fn store_with_rounds(dir: &std::path::Path) -> Store {
    let store = Store::open(dir, false).unwrap();
    let mut batch = Batch::new(1, 40);
    for v in [10u64, 20, 30, 40] {
        let (key, value) = round_row(v, &round(v));
        batch.put(Table::Round, key, value);
    }
    store.commit(&batch).unwrap();
    store
}

fn prune(store: &Store, keys: Vec<Vec<u8>>, cursor: u64) {
    let mut batch = Batch::new(41, cursor);
    for key in keys {
        batch.delete(Table::Round, key);
    }
    store.commit(&batch).unwrap();
}

#[test]
fn a_window_keeps_the_round_of_every_version_inside_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_with_rounds(dir.path());
    // Cursor 50, window 15: versions from 35 on must still read; 35's round is 30's.
    let keys = rounds_to_prune(&store, Some(15), 50, 100).unwrap();
    assert_eq!(
        keys,
        [10u64.to_be_bytes().to_vec(), 20u64.to_be_bytes().to_vec()]
    );
    prune(&store, keys, 50);
    assert_eq!(round_at(&store, 35).unwrap(), Some(round(30)));
    assert_eq!(round_at(&store, 50).unwrap(), Some(round(40)));
    assert_eq!(rounds_known_from(&store).unwrap(), Some(30));
    // Nothing more to prune at the same cursor.
    assert!(
        rounds_to_prune(&store, Some(15), 50, 100)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn no_window_a_short_ledger_or_a_small_limit_prune_less() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_with_rounds(dir.path());
    assert!(rounds_to_prune(&store, None, 50, 100).unwrap().is_empty());
    // The cursor is not yet a window past genesis.
    assert!(
        rounds_to_prune(&store, Some(60), 50, 100)
            .unwrap()
            .is_empty()
    );
    // A floor at a round update keeps that one.
    assert_eq!(
        rounds_to_prune(&store, Some(10), 40, 100).unwrap(),
        [10u64.to_be_bytes().to_vec(), 20u64.to_be_bytes().to_vec()]
    );
    // At most `limit` a time, oldest first.
    assert_eq!(
        rounds_to_prune(&store, Some(1), 50, 1).unwrap(),
        [10u64.to_be_bytes().to_vec()]
    );
}

/// Vault A: a seed row at 5, then writes at 20, 30 and 45. Vault B: written at 25 only.
fn store_with_history(dir: &std::path::Path) -> Store {
    let store = Store::open(dir, false).unwrap();
    let (a, b) = ([1u8; 30], [2u8; 30]);
    store
        .seed(&[(Table::VaultHistory, vault_history_key(&a, 5), vec![5])])
        .unwrap();
    let mut batch = Batch::new(1, 45);
    for (vault, v) in [(a, 20u64), (b, 25), (a, 30), (a, 45)] {
        batch.put(
            Table::VaultHistory,
            vault_history_key(&vault, v),
            vec![u8::try_from(v).unwrap()],
        );
        batch.put(
            Table::HistoryByVersion,
            [&v.to_be_bytes()[..], &vault[..]].concat(),
            Vec::new(),
        );
    }
    store.commit(&batch).unwrap();
    store
}

#[test]
fn history_out_of_the_window_goes_but_each_vault_keeps_its_balance_at_the_floor() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_with_history(dir.path());
    let (a, b) = ([1u8; 30], [2u8; 30]);
    // Cursor 50, window 18: the floor is 32. A's balance there is the row at 30: the seed's
    // row and the one at 20 go. B's only row, at 25, stays.
    let deletes = history_to_prune(&store, Some(18), 50, 100).unwrap();
    let mut batch = Batch::new(46, 50);
    for (table, key) in deletes {
        batch.delete(table, key);
    }
    store.commit(&batch).unwrap();
    let keys = |vault: &[u8; 30]| -> Vec<Vec<u8>> {
        store
            .scan_prefix(Table::VaultHistory, vault)
            .unwrap()
            .into_iter()
            .map(|(k, _)| k)
            .collect()
    };
    assert_eq!(
        keys(&a),
        [vault_history_key(&a, 30), vault_history_key(&a, 45)]
    );
    assert_eq!(keys(&b), [vault_history_key(&b, 25)]);
    // The entries before the floor are gone; 45's stays for later.
    let entries: Vec<u64> = store
        .scan_prefix(Table::HistoryByVersion, b"")
        .unwrap()
        .into_iter()
        .map(|(k, _)| u64::from_be_bytes(k[..8].try_into().unwrap()))
        .collect();
    assert_eq!(entries, [45]);
    // Without a window nothing goes.
    assert!(history_to_prune(&store, None, 50, 100).unwrap().is_empty());
}
