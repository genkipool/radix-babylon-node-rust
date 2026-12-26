#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

use radixd_index_store::{
    Batch, MARKERS_FROM, Marker, ROUNDS_FROM, Rows, Store, Table, marker_key, u64_value,
};
use radixd_ledger_types::RoundInfo;

use radixd_index_store::{version_key, versioned_key};

use std::sync::Arc;

use super::{Cuts, fees_to_prune, history_floor, history_to_prune, rounds_to_prune};
use crate::Pipeline;
use crate::rounds::{first_round, markers_from, round_at, round_row, rounds_known_from};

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
    let keys = rounds_to_prune(&store, &mut Cuts::default(), Some(15), 50, 100).unwrap();
    assert_eq!(
        keys,
        [10u64.to_be_bytes().to_vec(), 20u64.to_be_bytes().to_vec()]
    );
    prune(&store, keys, 50);
    assert_eq!(round_at(&store, 35).unwrap(), Some((30, round(30))));
    assert_eq!(round_at(&store, 50).unwrap(), Some((40, round(40))));
    assert_eq!(rounds_known_from(&store).unwrap(), Some(30));
    // Nothing more to prune at the same cursor.
    assert!(
        rounds_to_prune(&store, &mut Cuts::default(), Some(15), 50, 100)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn no_window_a_short_ledger_or_a_small_limit_prune_less() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_with_rounds(dir.path());
    assert!(
        rounds_to_prune(&store, &mut Cuts::default(), None, 50, 100)
            .unwrap()
            .is_empty()
    );
    // The cursor is not yet a window past genesis.
    assert!(
        rounds_to_prune(&store, &mut Cuts::default(), Some(60), 50, 100)
            .unwrap()
            .is_empty()
    );
    // A floor at a round update keeps that one.
    assert_eq!(
        rounds_to_prune(&store, &mut Cuts::default(), Some(10), 40, 100).unwrap(),
        [10u64.to_be_bytes().to_vec(), 20u64.to_be_bytes().to_vec()]
    );
    // At most `limit` a time, oldest first.
    assert_eq!(
        rounds_to_prune(&store, &mut Cuts::default(), Some(1), 50, 1).unwrap(),
        [10u64.to_be_bytes().to_vec()]
    );
}

/// Vault A: a seed row at 5, then writes at 20, 30 and 45. Vault B: written at 25 only.
fn store_with_history(dir: &std::path::Path) -> Store {
    let store = Store::open(dir, false).unwrap();
    let (a, b) = ([1u8; 30], [2u8; 30]);
    store
        .seed(&[(Table::VaultHistory, versioned_key(&a, 5), vec![5])])
        .unwrap();
    let mut batch = Batch::new(1, 45);
    for (vault, v) in [(a, 20u64), (b, 25), (a, 30), (a, 45)] {
        batch.put(
            Table::VaultHistory,
            versioned_key(&vault, v),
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
    let deletes = history_to_prune(&store, &mut Cuts::default(), 32, 100).unwrap();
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
    assert_eq!(keys(&a), [versioned_key(&a, 30), versioned_key(&a, 45)]);
    assert_eq!(keys(&b), [versioned_key(&b, 25)]);
    // The entries before the floor are gone; 45's stays for later.
    let entries: Vec<u64> = store
        .scan_prefix(Table::HistoryByVersion, b"")
        .unwrap()
        .into_iter()
        .map(|(k, _)| u64::from_be_bytes(k[..8].try_into().unwrap()))
        .collect();
    assert_eq!(entries, [45]);
    // Again at the same floor, nothing more goes.
    assert!(
        history_to_prune(&store, &mut Cuts::default(), 32, 100)
            .unwrap()
            .is_empty()
    );
}

/// A vault's rows are listed once, at its first entry: with one entry below the floor, and
/// with several.
#[test]
fn a_vault_is_cut_once_however_many_entries_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let (a, b) = ([1u8; 30], [2u8; 30]);
    let row = |vault: &[u8; 30], v| (Table::VaultHistory, versioned_key(vault, v));
    let entry = |vault: &[u8; 30], v: u64| {
        let key = [&v.to_be_bytes()[..], &vault[..]].concat();
        (Table::HistoryByVersion, key)
    };
    // A has a seed's row at 5, with no entry, and one write; B has two writes.
    let keys = [
        row(&a, 5),
        row(&a, 20),
        entry(&a, 20),
        row(&b, 10),
        row(&b, 25),
        entry(&b, 10),
        entry(&b, 25),
    ];
    store
        .seed(&keys.map(|(table, key)| (table, key, vec![1])))
        .unwrap();
    assert_eq!(
        history_to_prune(&store, &mut Cuts::default(), 32, 100).unwrap(),
        [
            entry(&b, 10),
            row(&b, 10),
            entry(&a, 20),
            row(&a, 5),
            entry(&b, 25),
        ]
    );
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
        (Table::VaultHistory, versioned_key(&d, 40), vec![40]),
    ];
    store.seed(&rows).unwrap();
    assert_eq!(
        history_to_prune(&store, &mut Cuts::default(), 32, 100).unwrap(),
        [(Table::HistoryByVersion, entry)]
    );
}

#[test]
fn the_history_floor_waits_for_a_window_and_a_round_and_never_passes_a_readable_version() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    // No round yet.
    assert_eq!(
        history_floor(&store, &Cuts::default(), Some(18), 50).unwrap(),
        None
    );
    drop(store);
    let store = store_with_rounds(dir.path());
    assert_eq!(
        history_floor(&store, &Cuts::default(), None, 50).unwrap(),
        None
    );
    assert_eq!(
        history_floor(&store, &Cuts::default(), Some(60), 50).unwrap(),
        None
    );
    // The first round row, 10, is the first readable version: the floor waits for it.
    assert_eq!(
        history_floor(&store, &Cuts::default(), Some(18), 50).unwrap(),
        Some(10)
    );
    // A first round row past `cursor - window` (rounds kept by hand) caps nothing.
    assert_eq!(
        history_floor(&store, &Cuts::default(), Some(45), 50).unwrap(),
        Some(5)
    );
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
        batch.put(Table::VaultHistory, versioned_key(&c, v), value);
        let entry = [&v.to_be_bytes()[..], &c[..]].concat();
        batch.put(Table::HistoryByVersion, entry, Vec::new());
    }
    store.commit(&batch).unwrap();
    let balance_at = |v: u64| {
        store
            .last_versioned(Table::VaultHistory, &c, v)
            .unwrap()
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

/// The mark says where the markers are all there: it goes up with what the pruning cuts, in the
/// same write, and never down to versions a seed left out.
#[test]
fn the_first_version_with_all_its_markers_goes_up_with_the_floor() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(store_with_rounds(dir.path()));
    let mut batch = Batch::new(41, 45);
    for version in [5, 9, 10, 29, 30, 31] {
        batch.put(
            Table::TxMarker,
            marker_key(Marker::User, version),
            Vec::new(),
        );
    }
    store.commit(&batch).unwrap();
    let marked = || {
        let mut seeker = store.seeker(Table::TxMarker);
        let first = seeker.marked(Marker::User, 0, true).unwrap();
        (markers_from(&*store).unwrap(), first)
    };
    assert_eq!(marked(), (0, Some(5)));
    let resume = || Pipeline::resume(store.clone(), 16).unwrap();
    // Without a window nothing is cut.
    prune_page(&mut resume(), &store, (46, 49));
    assert_eq!(marked(), (0, Some(5)));
    // The floor is 10 until the rounds before 30 are gone, then 30.
    let mut pipeline = resume().with_round_window(Some(18));
    for (page, want) in [
        ((50u64, 50u64), (10, Some(10))),
        ((51, 51), (30, Some(30))),
        ((52, 52), (30, Some(30))),
    ] {
        prune_page(&mut pipeline, &store, page);
        assert_eq!(marked(), want, "page {page:?}");
    }
    let mut batch = Batch::new(53, 53);
    batch.put(Table::Checkpoint, MARKERS_FROM.to_vec(), u64_value(31));
    store.commit(&batch).unwrap();
    prune_page(&mut pipeline, &store, (54, 54));
    assert_eq!(marked().0, 31, "a seed's own start stays");
}

/// Pieces of a cut go on from where the last one began: past what is already gone, and never past
/// a piece whose page was not written.
#[test]
fn a_piece_that_was_not_written_is_found_again() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let rows = [10u64, 11, 12, 13, 40].map(|v| (Table::TxFee, version_key(v), vec![1]));
    store.seed(&rows).unwrap();
    let mut cuts = Cuts::default();
    let piece = [version_key(10), version_key(11)];
    for _ in 0..2 {
        assert_eq!(fees_to_prune(&store, &mut cuts, 32, 2).unwrap(), piece);
        assert_eq!(cuts.fees, version_key(10));
    }
    let mut batch = Batch::new(1, 50);
    for key in piece {
        batch.delete(Table::TxFee, key);
    }
    store.commit(&batch).unwrap();
    assert_eq!(
        fees_to_prune(&store, &mut cuts, 32, 9).unwrap(),
        [version_key(12), version_key(13)]
    );
    assert_eq!(cuts.fees, version_key(12));
}

/// The mark moves with each piece of rounds cut, and no search of the rounds looks before it.
#[test]
fn rounds_are_not_looked_for_among_the_pruned_ones() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(store_with_rounds(dir.path()));
    let mark = || store.lookup(Table::Checkpoint, ROUNDS_FROM).unwrap();
    let starts = |found: Option<(u64, RoundInfo)>| found.map(|(start, _)| start);
    let resume = || Pipeline::resume(store.clone(), 16).unwrap();
    // Nothing cut, no mark.
    prune_page(&mut resume(), &store, (41, 49));
    assert_eq!(mark(), None);
    assert_eq!(starts(first_round(&*store).unwrap()), Some(10));
    // 10 and 20 go; 30 gives the round of every version from 32 on.
    let mut pipeline = resume().with_round_window(Some(18));
    prune_page(&mut pipeline, &store, (50, 50));
    assert_eq!(mark(), Some(u64_value(21)));
    // A page that cuts none leaves it.
    prune_page(&mut pipeline, &store, (51, 51));
    assert_eq!(mark(), Some(u64_value(21)));
    // A row before the mark, which no index has, tells whether a search goes there.
    let mut batch = Batch::new(52, 52);
    for v in [15u64, 21] {
        let (key, value) = round_row(v, &round(v));
        batch.put(Table::Round, key, value);
    }
    store.commit(&batch).unwrap();
    assert_eq!(starts(first_round(&*store).unwrap()), Some(21));
    assert_eq!(starts(round_at(&*store, 20).unwrap()), None);
    assert_eq!(starts(round_at(&*store, 21).unwrap()), Some(21));
    assert_eq!(starts(round_at(&*store, 35).unwrap()), Some(30));
}
