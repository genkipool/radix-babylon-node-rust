#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

use radixd_index_store::{Batch, Store, Table};
use radixd_ledger_types::RoundInfo;

use radixd_index_store::vault_history_key;

use std::sync::Arc;

use super::{Sweep, fees_to_prune, history_floor, history_to_prune, rounds_to_prune};
use crate::pipeline::{round_at, round_row, rounds_known_from};
use crate::{Pipeline, PipelineError};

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
    // A cut at 32: A's balance there is the row at 30, so the seed's row and the one at 20 go.
    // B's only row, at 25, stays.
    let deletes = history_to_prune(&store, 32, 100).unwrap();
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
    // Again at the same floor, nothing more goes.
    assert!(history_to_prune(&store, 32, 100).unwrap().is_empty());
}

#[test]
fn an_entry_whose_vault_has_no_row_goes_alone() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    // A stray `history_by_version` entry at 10, its vault without a row at or before the floor
    // (only one after it): the entry goes, the later row stays.
    let d = [4u8; 30];
    let entry = [&10u64.to_be_bytes()[..], &d[..]].concat();
    let rows = [
        (Table::HistoryByVersion, entry.clone(), Vec::new()),
        (Table::VaultHistory, vault_history_key(&d, 40), vec![40]),
    ];
    store.seed(&rows).unwrap();
    assert_eq!(
        history_to_prune(&store, 32, 100).unwrap(),
        [(Table::HistoryByVersion, entry)]
    );
}

#[test]
fn the_history_floor_waits_for_a_window_and_a_round_and_never_passes_a_readable_version() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    // No round yet.
    assert_eq!(history_floor(&store, Some(18), 50).unwrap(), None);
    drop(store);
    let store = store_with_rounds(dir.path());
    assert_eq!(history_floor(&store, None, 50).unwrap(), None);
    assert_eq!(history_floor(&store, Some(60), 50).unwrap(), None);
    // The first round row, 10, is the first readable version: the floor waits for it.
    assert_eq!(history_floor(&store, Some(18), 50).unwrap(), Some(10));
    // A first round row past `cursor - window` (rounds kept by hand) caps nothing.
    assert_eq!(history_floor(&store, Some(45), 50).unwrap(), Some(5));
}

/// One page's prune, by the pipeline itself.
fn prune_page(pipeline: &mut Pipeline, store: &Store, (first, cursor): (u64, u64)) {
    let mut batch = Batch::new(first, cursor);
    pipeline.prune_window(&mut batch, cursor).unwrap();
    store.commit(&batch).unwrap();
}

#[test]
fn history_is_never_cut_past_the_first_version_still_readable() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(store_with_rounds(dir.path()));
    let c = [3u8; 30];
    let mut batch = Batch::new(41, 45);
    // A fee before the floor, which the first page cuts, and one inside the window.
    batch.put(Table::TxFee, 20u64.to_be_bytes().to_vec(), vec![1]);
    batch.put(Table::TxFee, 31u64.to_be_bytes().to_vec(), vec![1]);
    for v in [25u64, 31] {
        let value = vec![u8::try_from(v).unwrap()];
        batch.put(Table::VaultHistory, vault_history_key(&c, v), value);
        let entry = [&v.to_be_bytes()[..], &c[..]].concat();
        batch.put(Table::HistoryByVersion, entry, Vec::new());
    }
    store.commit(&batch).unwrap();
    let balance_at = |v: u64| {
        store
            .last_at_or_before(Table::VaultHistory, &vault_history_key(&c, v))
            .unwrap()
            .filter(|(k, _)| k.starts_with(&c))
            .map(|(_, value)| value)
    };
    // Cursor 50, window 18: `cursor - window` is 32, but the round kept for it is 30's, so reads
    // at 30 and 31 stay allowed. C's balance at 30 is the row at 25's, on every page.
    let mut pipeline = Pipeline::resume(store.clone(), 16)
        .unwrap()
        .with_round_window(Some(18));
    for page in [(46u64, 50u64), (51, 51), (52, 52)] {
        prune_page(&mut pipeline, &store, page);
        assert_eq!(rounds_known_from(&store).unwrap(), Some(30));
        assert_eq!(balance_at(30), Some(vec![25]), "page {page:?}");
        assert_eq!(balance_at(31), Some(vec![31]), "page {page:?}");
    }
    // The floor is read before a page's batch is written, so the first page still cuts at the
    // oldest round (10) and the next ones at 30: by then the fee at 20 and 25's entry are gone.
    let fees = store.scan_prefix(Table::TxFee, b"").unwrap();
    assert_eq!(fees, [(31u64.to_be_bytes().to_vec(), vec![1])]);
    let entries = store.scan_prefix(Table::HistoryByVersion, b"").unwrap();
    assert_eq!(entries.len(), 1, "31's entry stays");
}

/// `entry ‖ version`, as the swept tables key their rows.
fn versioned(entry: &[u8], v: u64) -> Vec<u8> {
    [entry, &v.to_be_bytes()[..]].concat()
}

/// Rows in every swept table, and in `tx_fee`. Cut at 32, the stale ones are: `entity_tx`
/// e@10 and f@31; `kv_entry` x@5 and x@20 (x keeps 30, its row at the floor, and 45); `nf_data`
/// n@31 (n keeps 32); `tx_fee` 10 and 31. Nothing in `metadata_entry`, whose m@33 is past the
/// floor, and y's only row stays.
fn store_with_swept_rows(dir: &std::path::Path) -> (Store, Vec<(Table, Vec<u8>)>) {
    let store = Store::open(dir, false).unwrap();
    let (e, f, x, y, m, n) = (
        [1u8; 30],
        [2u8; 30],
        b"x-key".as_slice(),
        b"y".as_slice(),
        b"m",
        b"nn",
    );
    let rows = [
        (Table::EntityTx, versioned(&e, 10)),
        (Table::EntityTx, versioned(&e, 40)),
        (Table::EntityTx, versioned(&f, 31)),
        (Table::EntityTx, versioned(&f, 32)),
        (Table::KvEntry, versioned(x, 5)),
        (Table::KvEntry, versioned(x, 20)),
        (Table::KvEntry, versioned(x, 30)),
        (Table::KvEntry, versioned(x, 45)),
        (Table::KvEntry, versioned(y, 25)),
        (Table::MetadataEntry, versioned(m, 20)),
        (Table::MetadataEntry, versioned(m, 33)),
        (Table::NfData, versioned(n, 31)),
        (Table::NfData, versioned(n, 32)),
        (Table::ResourceSupply, versioned(&[3u8; 30], 12)),
        (Table::ResourceSupply, versioned(&[3u8; 30], 30)),
        (Table::ResourceSupply, versioned(&[3u8; 30], 50)),
        (Table::ResourceSupply, versioned(&[4u8; 30], 31)),
        (Table::TxFee, 10u64.to_be_bytes().to_vec()),
        (Table::TxFee, 31u64.to_be_bytes().to_vec()),
        (Table::TxFee, 32u64.to_be_bytes().to_vec()),
    ];
    let seeded: Vec<_> = rows.iter().map(|(t, k)| (*t, k.clone(), vec![1])).collect();
    store.seed(&seeded).unwrap();
    let stale = vec![
        (Table::EntityTx, versioned(&e, 10)),
        (Table::EntityTx, versioned(&f, 31)),
        (Table::KvEntry, versioned(x, 5)),
        (Table::KvEntry, versioned(x, 20)),
        (Table::NfData, versioned(n, 31)),
        (Table::ResourceSupply, versioned(&[3u8; 30], 12)),
    ];
    (store, stale)
}

#[test]
fn one_sweep_finds_every_stale_row_and_fees_before_the_floor_go() {
    let dir = tempfile::tempdir().unwrap();
    let (store, stale) = store_with_swept_rows(dir.path());
    let mut sweep = Sweep::default();
    assert_eq!(sweep.next(&store, 32, 100).unwrap(), stale);
    assert_eq!(
        fees_to_prune(&store, 32, 100).unwrap(),
        [10u64.to_be_bytes().to_vec(), 31u64.to_be_bytes().to_vec()]
    );
}

#[test]
fn a_small_limit_sweeps_the_same_rows_over_several_calls_and_goes_round_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, stale) = store_with_swept_rows(dir.path());
    let mut sweep = Sweep::default();
    let mut found = Vec::new();
    // 17 swept keys, read 2 a call with one read again where each piece ends: x's run is split.
    for _ in 0..16 {
        found.extend(sweep.next(&store, 32, 2).unwrap());
    }
    found.dedup();
    assert_eq!(found, stale);
    // Delete them; a second round finds nothing more.
    let mut batch = Batch::new(1, 50);
    for (table, key) in found {
        batch.delete(table, key);
    }
    store.commit(&batch).unwrap();
    for _ in 0..16 {
        assert!(sweep.next(&store, 32, 2).unwrap().is_empty());
    }
}

#[test]
fn a_swept_key_without_a_version_stops_the_sweep() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store
        .seed(&[(Table::KvEntry, b"short".to_vec(), vec![1])])
        .unwrap();
    // `entity_tx` is empty, so the sweep reaches `kv_entry` in the same call.
    assert!(matches!(
        Sweep::default().next(&store, 32, 100),
        Err(PipelineError::BadSweptKey)
    ));
    let store2_dir = tempfile::tempdir().unwrap();
    let store2 = Store::open(store2_dir.path(), false).unwrap();
    let rows = [
        (Table::KvEntry, versioned(b"k", 1), vec![1]),
        (Table::KvEntry, b"tiny".to_vec(), vec![1]),
    ];
    store2.seed(&rows).unwrap();
    // A short key after a good one: found as the good one's successor.
    assert!(matches!(
        Sweep::default().next(&store2, 32, 100),
        Err(PipelineError::BadSweptKey)
    ));
}

#[test]
fn a_zero_limit_sweeps_nothing_and_starts_again_where_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let (store, stale) = store_with_swept_rows(dir.path());
    let mut sweep = Sweep::default();
    assert!(sweep.next(&store, 32, 0).unwrap().is_empty());
    assert_eq!(sweep.next(&store, 32, 100).unwrap(), stale);
}
