//! The whole path from genesis: pages verified against their roots, indexed and committed; a
//! restart re-verifies from the last epoch start and ends with the same tables.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::sync::Arc;

use radixd_index_store::{Batch, Rows, Store, Table};
use radixd_indexer::{IndexError, Pipeline, PipelineError};
use radixd_ledger_source::Transaction;

mod common;
use common::transactions;

/// Mainnet's genesis (versions 1 to 9) from the corpus every `cargo test` has.
fn genesis() -> Vec<Transaction> {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30)
        .unwrap()
        .transactions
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
    // The tables only the pipeline writes hold rows (no subintents: they came with Cuttlefish).
    for table in [Table::Round, Table::ImplicitBadge] {
        let rows = continuous.scan_prefix(table, b"").unwrap();
        assert!(!rows.is_empty(), "{table:?} is empty");
    }
    assert_eq!(dump(&continuous), dump(&store));
    eprintln!(
        "{} transactions verified and indexed in {:.2} s ({:.0}/s); last epoch start {epoch_start}; \
         stopped at {half}, re-verified from {resumes_at}, tables identical",
        txs.len(),
        took.as_secs_f64(),
        txs.len() as f64 / took.as_secs_f64()
    );
}

/// Genesis indexed in one page and in pages of 4 with a reopen between them: the same tables;
/// a page given again writes nothing; a transaction changed by one byte is refused.
#[test]
fn genesis_is_verified_and_indexed_the_same_in_any_pages() {
    let txs = genesis();
    assert_eq!(txs.len(), 9);
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let whole = Arc::new(Store::open(a.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(whole.clone(), 16).unwrap();
    assert_eq!(pipeline.wanted_from(), 1);
    let fed = pipeline.take_page(&txs).unwrap();
    assert_eq!((fed.verified, fed.written), (9, 9));
    assert_eq!(whole.cursor().unwrap(), Some(9));
    let (held, cached) = pipeline.links_in_memory();
    assert_eq!(held, 0, "nothing held once committed");
    assert!(cached > 1, "links just written are kept at hand: {cached}");
    // No epoch ends in genesis: a reopen verifies again from before it.
    assert_eq!(
        whole.lookup(Table::Checkpoint, b"epoch_start").unwrap(),
        None
    );

    let store = Arc::new(Store::open(b.path(), false).unwrap());
    let mut first = Pipeline::resume(store.clone(), 16).unwrap();
    assert_eq!(first.take_page(&txs[..4]).unwrap().written, 4);
    drop(first);
    let mut reopened = Pipeline::resume(store.clone(), 16).unwrap();
    assert_eq!(reopened.wanted_from(), 1);
    let fed = reopened.take_page(&txs).unwrap();
    assert_eq!((fed.verified, fed.written), (9, 5));
    assert_eq!(dump(&whole), dump(&store));

    // A page already in the tables: verified again, nothing written.
    let before = dump(&whole);
    let fed = Pipeline::resume(whole.clone(), 16)
        .unwrap()
        .take_page(&txs)
        .unwrap();
    assert_eq!((fed.verified, fed.written), (9, 0));
    assert_eq!(dump(&whole), before);

    // One byte changed in the next transaction's payload: refused, nothing written.
    let c = tempfile::tempdir().unwrap();
    let empty = Arc::new(Store::open(c.path(), false).unwrap());
    let mut bad = txs[..2].to_vec();
    let last = bad[1].raw.len() - 1;
    bad[1].raw[last] ^= 1;
    let refused = Pipeline::resume(empty.clone(), 16).unwrap().take_page(&bad);
    assert!(
        matches!(refused, Err(PipelineError::Verify(_))),
        "{refused:?}"
    );
    assert_eq!(empty.cursor().unwrap(), None);
}

/// A stretch that meets a row it cannot read writes nothing, and what was learned from it is not
/// kept.
#[test]
fn a_stretch_that_is_not_written_is_forgotten() {
    let txs = genesis();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(store.clone(), 16).unwrap();
    pipeline.take_page(&txs[..4]).unwrap();
    let supplies = store.scan_prefix(Table::ResourceSupply, b"").unwrap();
    assert!(!supplies.is_empty());
    let mut batch = Batch::new(5, 5);
    for (key, _) in &supplies {
        batch.put(Table::ResourceSupply, key.to_vec(), vec![1]);
    }
    store.commit(&batch).unwrap();
    let before = dump(&store);
    let refused = pipeline.take_page(&txs[4..]);
    let why = "malformed ResourceSupply row";
    assert!(
        matches!(&refused, Err(PipelineError::Index(IndexError::Store(_, w))) if w == why),
        "{refused:?}"
    );
    assert_eq!(pipeline.links_in_memory().0, 0, "nothing learned is kept");
    assert_eq!(dump(&store), before);
}
