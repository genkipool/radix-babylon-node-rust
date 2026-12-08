//! The same ledger, indexed in stretches of different sizes, gives identical tables; replaying
//! stretches already written changes nothing.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use radixd_index_store::{Applied, Store, Table};
use radixd_indexer::{restore_ancestry, stretch_batch};
use radixd_ingest::Ancestry;
use radixd_ledger_types::LedgerTransactionReceipt;

fn receipts() -> Vec<(u64, LedgerTransactionReceipt)> {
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
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        for t in page.transactions {
            out.push((
                t.state_version,
                radixd_ledger_types::decode_receipt(&t.receipt).unwrap(),
            ));
        }
    }
    out
}

fn index(
    store: &Store,
    receipts: &[(u64, LedgerTransactionReceipt)],
    stretch: usize,
) -> std::time::Duration {
    let mut ancestry = Ancestry::default();
    let started = std::time::Instant::now();
    for chunk in receipts.chunks(stretch) {
        let batch = stretch_batch(chunk, &mut ancestry).unwrap();
        assert_eq!(store.commit(&batch).unwrap(), Applied::Written);
    }
    started.elapsed()
}

fn dump(store: &Store) -> Vec<(Table, Vec<radixd_index_store::Row>)> {
    Table::ALL
        .iter()
        .map(|t| (*t, store.scan_prefix(*t, b"").unwrap()))
        .collect()
}

#[test]
#[ignore = "needs N10a pages from genesis saved from a node"]
fn stretches_of_any_size_give_identical_tables() {
    let receipts = receipts();
    assert!(!receipts.is_empty());
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (sa, sb) = (
        Store::open(a.path(), false).unwrap(),
        Store::open(b.path(), false).unwrap(),
    );
    let took = index(&sa, &receipts, 1000);
    index(&sb, &receipts, 137);
    let (da, db) = (dump(&sa), dump(&sb));
    assert_eq!(da, db);
    // Replaying the first stretches (as after a restart that lost the cursor read) is a no-op.
    let mut ancestry = Ancestry::default();
    for chunk in receipts.chunks(1000).take(3) {
        assert_eq!(
            sa.commit(&stretch_batch(chunk, &mut ancestry).unwrap())
                .unwrap(),
            Applied::AlreadyApplied
        );
    }
    assert_eq!(dump(&sa), da);
    let rows: Vec<String> = da
        .iter()
        .map(|(t, r)| format!("{} {}", t.cf_name(), r.len()))
        .collect();
    eprintln!(
        "{} transactions indexed in {:.2} s ({:.0}/s) with stretches of 1000; identical with 137; rows: {}",
        receipts.len(),
        took.as_secs_f64(),
        receipts.len() as f64 / took.as_secs_f64(),
        rows.join(", ")
    );
}

#[test]
#[ignore = "needs N10a pages from genesis saved from a node"]
fn a_restart_carries_on_from_the_tables_alone() {
    let receipts = receipts();
    let half = receipts.len() / 2;
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let continuous = Store::open(a.path(), false).unwrap();
    index(&continuous, &receipts, 1000);
    {
        let s = Store::open(b.path(), false).unwrap();
        index(&s, &receipts[..half], 1000);
    }
    // A new process: nothing in memory, only the tables.
    let s = Store::open(b.path(), false).unwrap();
    assert_eq!(s.cursor().unwrap(), Some(receipts[half - 1].0));
    let mut ancestry = restore_ancestry(&s).unwrap();
    for chunk in receipts[half..].chunks(1000) {
        assert_eq!(
            s.commit(&stretch_batch(chunk, &mut ancestry).unwrap())
                .unwrap(),
            Applied::Written
        );
    }
    let (dc, dr) = (dump(&continuous), dump(&s));
    assert!(
        dc.iter().all(|(_, rows)| !rows.is_empty()),
        "every table has rows"
    );
    assert_eq!(dc, dr);
    eprintln!(
        "restarted at version {} from the tables alone; all tables identical to a continuous run",
        receipts[half - 1].0
    );
}
