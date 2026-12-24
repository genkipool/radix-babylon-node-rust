//! The kept window on mainnet from genesis: an index with a short window answers every read it
//! still allows exactly as one that keeps everything, and holds fewer rows.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::collections::BTreeSet;
use std::sync::Arc;

use radixd_index_store::{Rows, Store, Table};
use radixd_indexer::{Pipeline, round_at, rounds_known_from};
use radixd_ledger_source::Transaction;

/// The versioned history tables: `entry ‖ version` keys, the last row at or before a version
/// is the entry then.
const VERSIONED: [Table; 11] = [
    Table::VaultHistory,
    Table::KvEntry,
    Table::KvCount,
    Table::MetadataEntry,
    Table::MetadataCount,
    Table::NfData,
    Table::Substate,
    Table::ResourcePreferenceEntry,
    Table::AuthorizedDepositorEntry,
    Table::LockerTouch,
    Table::ResourceSupply,
];

fn transactions() -> Vec<Transaction> {
    let mut out = Vec::new();
    for path in std::env::var("RADIXD_N10A_PAGES")
        .unwrap_or_default()
        .split(',')
    {
        let body = std::fs::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        out.extend(
            radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30)
                .unwrap()
                .transactions,
        );
    }
    out
}

fn index(txs: &[Transaction], window: Option<u64>) -> (tempfile::TempDir, Arc<Store>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(store.clone(), 4096)
        .unwrap()
        .with_round_window(window);
    for page in txs.chunks(1000) {
        pipeline.take_page(page).unwrap();
    }
    (dir, store)
}

fn split(key: &[u8]) -> (&[u8], u64) {
    let (entry, v) = key.split_last_chunk::<8>().unwrap();
    (entry, u64::from_be_bytes(*v))
}

/// The row of `entry` in force at `v`: its last at or before it.
fn at(store: &Store, table: Table, entry: &[u8], v: u64) -> Option<(Vec<u8>, Vec<u8>)> {
    let probe = [entry, &v.to_be_bytes()[..]].concat();
    store
        .last_at_or_before(table, &probe)
        .unwrap()
        .filter(|(k, _)| k.len() == probe.len() && split(k).0 == entry)
}

/// The first `entity_tx` row of `entity` after `v`, what a read at `v` looks at.
fn tx_after(store: &Store, entity: &[u8], v: u64) -> Option<Vec<u8>> {
    let probe = [entity, &(v + 1).to_be_bytes()[..]].concat();
    store
        .first_at_or_after(Table::EntityTx, &probe)
        .unwrap()
        .map(|(k, _)| k)
        .filter(|k| k.starts_with(entity))
}

fn entries(store: &Store, table: Table) -> BTreeSet<Vec<u8>> {
    store
        .scan_prefix(table, b"")
        .unwrap()
        .iter()
        .map(|(k, _)| split(k).0.to_vec())
        .collect()
}

fn keys(store: &Store, table: Table) -> BTreeSet<Vec<u8>> {
    store
        .scan_prefix(table, b"")
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect()
}

fn rows(store: &Store, table: Table) -> usize {
    store.scan_prefix(table, b"").unwrap().len()
}

/// Exactly what every read from `from` on needs, and nothing that was not there: per entry,
/// every row after `from` and the last one at or before it (an `entity_tx` read looks only
/// after its version, so it needs no row at or before `from`).
fn keeps_exactly_what_reads_need(all: &Store, cut: &Store, table: Table, from: u64) {
    let (whole, kept) = (keys(all, table), keys(cut, table));
    assert!(
        kept.is_subset(&whole),
        "{table:?}: a row the whole history lacks"
    );
    let mut needed = BTreeSet::new();
    let mut last_at_from: Option<&Vec<u8>> = None;
    let ordered: Vec<&Vec<u8>> = whole.iter().collect();
    for (i, &key) in ordered.iter().enumerate() {
        let (entry, v) = split(key);
        if v > from {
            needed.insert(key.clone());
        } else if table != Table::EntityTx {
            last_at_from = Some(key);
        }
        if ordered.get(i + 1).is_none_or(|n| split(n).0 != entry) {
            needed.extend(last_at_from.take().cloned());
        }
    }
    assert!(
        needed.is_subset(&kept),
        "{table:?}: a row a read needs is gone"
    );
}

/// A sample of reads, made the way the routes make them.
fn sampled_reads_agree(all: &Store, cut: &Store, versions: &[u64]) {
    for table in VERSIONED {
        for entry in entries(all, table).iter().step_by(97) {
            for &v in versions {
                assert_eq!(
                    at(cut, table, entry, v),
                    at(all, table, entry, v),
                    "{table:?} at {v}"
                );
            }
        }
    }
    for entity in entries(all, Table::EntityTx).iter().step_by(97) {
        for &v in versions {
            assert_eq!(
                tx_after(cut, entity, v),
                tx_after(all, entity, v),
                "entity_tx at {v}"
            );
        }
    }
}

#[test]
#[ignore = "needs pages from genesis (about 1 GB): scripts/qa/real-data-tests.sh"]
fn a_short_window_answers_every_read_it_allows_as_the_whole_history_does() {
    let txs = transactions();
    let cursor = txs.last().unwrap().state_version;
    let window = cursor / 5;
    let (_a, all) = index(&txs, None);
    let (_b, cut) = index(&txs, Some(window));
    let from = rounds_known_from(&cut).unwrap().unwrap();
    let first = rounds_known_from(&all).unwrap().unwrap();
    assert!(
        first < from && from <= cursor - window,
        "rounds were not cut: {first}, {from}"
    );
    let step = (cursor - from) / 16;
    let versions: Vec<u64> = (0..=16)
        .map(|i| from + i * step)
        .chain([from + 1, cursor])
        .collect();
    for &v in &versions {
        assert_eq!(
            round_at(&*cut, v).unwrap(),
            round_at(&*all, v).unwrap(),
            "round at {v}"
        );
    }
    for table in VERSIONED.into_iter().chain([Table::EntityTx]) {
        keeps_exactly_what_reads_need(&all, &cut, table, from);
    }
    sampled_reads_agree(&all, &cut, &versions);
    // The fee rows a read may still need (from the first readable version on) all stay.
    let fees_from = |s: &Store| {
        s.scan_prefix(Table::TxFee, b"")
            .unwrap()
            .into_iter()
            .filter(|(k, _)| u64::from_be_bytes(k[..8].try_into().unwrap()) >= from)
            .collect::<Vec<_>>()
    };
    assert_eq!(fees_from(&cut), fees_from(&all));
    // And the window held fewer rows where history repeats.
    for table in [
        Table::Round,
        Table::EntityTx,
        Table::TxFee,
        Table::VaultHistory,
    ] {
        let (kept, whole) = (rows(&cut, table), rows(&all, table));
        eprintln!("{table:?}: {kept} of {whole} rows kept");
        assert!(kept < whole, "{table:?}: {kept} of {whole}");
    }
    for table in VERSIONED {
        eprintln!(
            "{table:?}: {} of {} rows kept",
            rows(&cut, table),
            rows(&all, table)
        );
    }
}
