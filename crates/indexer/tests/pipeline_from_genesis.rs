//! The whole path from genesis: pages verified against their roots, indexed and committed; a
//! restart re-verifies from the last epoch start and ends with the same tables.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::sync::Arc;

use radixd_index_store::{Store, Table};
use radixd_indexer::Pipeline;
use radixd_ledger_source::Transaction;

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

fn dump(store: &Store) -> Vec<Vec<radixd_index_store::Row>> {
    Table::ALL
        .iter()
        .map(|t| store.scan_prefix(*t, b"").unwrap())
        .collect()
}

fn run(pipeline: &mut Pipeline, txs: &[Transaction], until: u64) -> usize {
    let mut written = 0;
    loop {
        let from = pipeline.wanted_from();
        if from > until {
            return written;
        }
        let start = txs.iter().position(|t| t.state_version == from).unwrap();
        let end = (start + 1000)
            .min(txs.len())
            .min(start + (until + 1 - from) as usize);
        written += pipeline.take_page(&txs[start..end]).unwrap().written;
    }
}

#[test]
#[ignore = "needs pages from genesis past the first epoch checkpoint (about 1 GB): scripts/qa/real-data-tests.sh"]
fn verified_indexing_survives_a_restart() {
    let txs = transactions();
    let top = txs.last().unwrap().state_version;
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let continuous = Arc::new(Store::open(a.path(), false).unwrap());
    let started = std::time::Instant::now();
    let written = run(
        &mut Pipeline::resume(continuous.clone(), 4096).unwrap(),
        &txs,
        top,
    );
    let took = started.elapsed();
    assert_eq!(written, txs.len());
    let checkpoint = continuous
        .lookup(Table::Checkpoint, b"epoch_start")
        .unwrap()
        .unwrap();
    let epoch_start = u64::from_be_bytes(checkpoint[..8].try_into().unwrap());

    let store = Arc::new(Store::open(b.path(), false).unwrap());
    let half = top / 2;
    run(
        &mut Pipeline::resume(store.clone(), 4096).unwrap(),
        &txs,
        half,
    );
    drop(store);
    let store = Arc::new(Store::open(b.path(), false).unwrap());
    let mut reopened = Pipeline::resume(store.clone(), 4096).unwrap();
    let resumes_at = reopened.wanted_from();
    assert!(
        resumes_at <= half + 1,
        "re-verifies from the epoch start, not past the cursor"
    );
    let rewritten = run(&mut reopened, &txs, top);
    assert_eq!(rewritten as u64, top - half);
    assert_eq!(dump(&continuous), dump(&store));
    eprintln!(
        "{} transactions verified and indexed in {:.2} s ({:.0}/s); last epoch start {epoch_start}; \
         stopped at {half}, re-verified from {resumes_at}, tables identical",
        txs.len(),
        took.as_secs_f64(),
        txs.len() as f64 / took.as_secs_f64()
    );
}
