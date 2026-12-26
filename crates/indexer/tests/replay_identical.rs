//! The same ledger, indexed in stretches of different sizes, gives identical tables; committing
//! stretches already written changes nothing.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use radixd_index_store::{Applied, Batch, Rows, Store, Table};
use radixd_indexer::{index_and_commit, restore_ancestry, store_backed_ancestry, stretch_batch};
use radixd_ingest::Ancestry;
use radixd_ledger_types::LedgerTransactionReceipt;

fn receipts() -> Vec<(u64, LedgerTransactionReceipt)> {
    let mut out = Vec::new();
    // Without the variable: the corpus' first page from genesis (versions 1-9).
    for path in radixd_testdata::var_or("RADIXD_N10A_PAGES", || {
        radixd_testdata::mainnet("genesis-1")
    })
    .split(',')
    {
        let body = radixd_testdata::read(path).unwrap();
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

/// Indexes them all; how long it took, and the first three batches.
fn index(
    store: &Store,
    receipts: &[(u64, LedgerTransactionReceipt)],
    stretch: usize,
) -> (std::time::Duration, Vec<Batch>) {
    let mut ancestry = Ancestry::default();
    let mut first = Vec::new();
    let started = std::time::Instant::now();
    for chunk in receipts.chunks(stretch) {
        let batch = stretch_batch(chunk, &mut ancestry, store).unwrap();
        assert_eq!(store.commit(&batch).unwrap(), Applied::Written);
        if first.len() < 3 {
            first.push(batch);
        }
    }
    (started.elapsed(), first)
}

fn dump(store: &Store) -> Vec<(Table, Vec<radixd_index_store::Row>)> {
    Table::ALL
        .iter()
        .map(|t| (*t, store.scan_prefix(*t, b"").unwrap()))
        .collect()
}

#[test]
fn stretches_of_any_size_give_identical_tables() {
    let receipts = receipts();
    assert!(!receipts.is_empty());
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (sa, sb) = (
        Store::open(a.path(), false).unwrap(),
        Store::open(b.path(), false).unwrap(),
    );
    let (took, first) = index(&sa, &receipts, 1000);
    index(&sb, &receipts, 137);
    let (da, db) = (dump(&sa), dump(&sb));
    assert_eq!(da, db);
    // Committing the first batches again is a no-op. They are the ones written then: a batch is
    // built from the tables just before its stretch (a holder's amount), so it cannot be built
    // again later. The pipeline never does: it skips what the cursor covers (its restart over
    // these pages is `pipeline_from_genesis.rs`).
    for batch in &first {
        assert_eq!(sa.commit(batch).unwrap(), Applied::AlreadyApplied);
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
#[ignore = "needs pages from genesis that fill every table (about 1 GB): scripts/qa/real-data-tests.sh"]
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
            s.commit(&stretch_batch(chunk, &mut ancestry, &s).unwrap())
                .unwrap(),
            Applied::Written
        );
    }
    let (dc, dr) = (dump(&continuous), dump(&s));
    // Account rules and lockers came with later protocol updates (Bottlenose and on): pages from
    // genesis hold none, so their tables may be empty here (their indexing has unit tests in
    // `account_rules_tests.rs` and `lockers_tests.rs`; a restart across them is not tested yet).
    let later_features = |t: &Table| {
        matches!(
            t,
            Table::ResourcePreference
                | Table::ResourcePreferenceOrder
                | Table::ResourcePreferenceEntry
                | Table::AuthorizedDepositor
                | Table::AuthorizedDepositorOrder
                | Table::AuthorizedDepositorEntry
                | Table::LockerEntry
                | Table::LockerOf
                | Table::LockerVault
                | Table::LockerTouch
        )
    };
    let empty: Vec<_> = dc
        .iter()
        .filter(|(t, rows)| {
            // `seed_pending` is the seed's scratch space: the indexer never writes it. The others
            // are written by the pipeline, not by `stretch_batch`: `pipeline_from_genesis.rs`.
            rows.is_empty()
                && !matches!(
                    t,
                    Table::Checkpoint
                        | Table::Round
                        | Table::Subintent
                        | Table::ImplicitBadge
                        | Table::SeedPending
                )
                && !later_features(t)
        })
        .map(|(t, _)| *t)
        .collect();
    assert!(
        empty.is_empty(),
        "every table genesis-era pages can fill has rows; empty: {empty:?}"
    );
    assert_eq!(dc, dr);
    eprintln!(
        "restarted at version {} from the tables alone; all tables identical to a continuous run",
        receipts[half - 1].0
    );
}

#[test]
fn a_small_cache_reading_the_tables_gives_the_same_tables() {
    let receipts = receipts();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let reference = Store::open(a.path(), false).unwrap();
    index(&reference, &receipts, 1000);
    let store = std::sync::Arc::new(Store::open(b.path(), false).unwrap());
    // 4096 links of each kind against ~630 000 written: almost every old link is read back.
    let mut ancestry = store_backed_ancestry(store.clone(), 4096);
    let started = std::time::Instant::now();
    let mut most = 0;
    for chunk in receipts.chunks(1000) {
        assert_eq!(
            index_and_commit(&store, chunk, &mut ancestry).unwrap(),
            Applied::Written
        );
        let (pending, cached) = ancestry.held();
        assert_eq!(pending, 0);
        most = most.max(cached);
    }
    let took = started.elapsed();
    assert!(most <= 2 * 4096, "cache bounded: {most}");
    assert_eq!(dump(&reference), dump(&store));
    eprintln!(
        "cache of 4096 per kind (most held {most}): tables identical; {} transactions in {:.2} s ({:.0}/s)",
        receipts.len(),
        took.as_secs_f64(),
        receipts.len() as f64 / took.as_secs_f64()
    );
}
