#![allow(clippy::unwrap_used, reason = "tests")]

use radixd_index_store::{Batch, Store, Table};

use super::{Kept, Sweep, how_kept};
use crate::PipelineError;

/// `entry ‖ version`, as the swept tables key their rows.
fn versioned(entry: &[u8], v: u64) -> Vec<u8> {
    [entry, &v.to_be_bytes()[..]].concat()
}

/// Rows in several swept tables, and in `tx_fee`. Cut at 32, the stale ones are: `entity_tx`
/// e@10 and f@31; `kv_entry` x@5 and x@20 (x keeps 30, its row at the floor, and 45); `nf_data`
/// n@31 (n keeps 32); `substate` s-field@7 (it keeps 32); `tx_fee` 10 and 31. Nothing in `metadata_entry`, whose m@33 is past the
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
        (Table::Substate, versioned(b"s-field", 7)),
        (Table::Substate, versioned(b"s-field", 32)),
        (Table::Substate, versioned(b"s-other", 8)),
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
        (Table::NfData, versioned(n, 31)),
        (Table::KvEntry, versioned(x, 5)),
        (Table::KvEntry, versioned(x, 20)),
        (Table::Substate, versioned(b"s-field", 7)),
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
        crate::prune::fees_to_prune(&store, &mut crate::prune::Cuts::default(), 32, 100).unwrap(),
        [10u64.to_be_bytes().to_vec(), 31u64.to_be_bytes().to_vec()]
    );
}

#[test]
fn a_small_limit_sweeps_the_same_rows_over_several_calls_and_goes_round_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, stale) = store_with_swept_rows(dir.path());
    let mut sweep = Sweep::default();
    let mut found = Vec::new();
    // 20 swept keys, read 2 a call with one read again where each piece ends: x's run is split.
    for _ in 0..17 {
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
    for _ in 0..17 {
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

/// Every table keyed `entry ‖ version` is swept: two writes of one entry before the floor leave
/// the last in each, and a call with room for all of them goes once round.
#[test]
fn every_versioned_table_keeps_only_an_entry_s_last_row_before_the_floor() {
    let versioned_tables: Vec<Table> = Table::ALL
        .into_iter()
        .filter(|t| how_kept(*t) == Kept::LastOfEntry)
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let rows: Vec<_> = versioned_tables
        .iter()
        .flat_map(|t| [10u64, 20, 40].map(|v| (*t, versioned(b"entry", v), vec![1])))
        .collect();
    store.seed(&rows).unwrap();
    let stale: Vec<_> = versioned_tables
        .iter()
        .map(|t| (*t, versioned(b"entry", 10)))
        .collect();
    let mut sweep = Sweep::default();
    assert_eq!(sweep.next(&store, 32, 1000).unwrap(), stale);
    assert_eq!(sweep.next(&store, 32, 1000).unwrap(), stale);
}
