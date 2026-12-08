//! Follows a node's N10a stream (`/core/stream/ledger-transactions`) into the index. One thread
//! downloads and checks pages ahead; the caller's thread verifies, indexes and commits them in
//! order, so the network and the work overlap. Every page is checked before it is used, and a
//! refused page stops the sync instead of being skipped.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use radixd_indexer::{Pipeline, PipelineError};
use radixd_ledger_source::{Cursor, PageError, RequestError, Transaction};

/// Where to read and how much at once.
#[derive(Debug, Clone)]
pub struct Source {
    /// Base URL of the node's Core API, e.g. `http://127.0.0.1:3333`.
    pub core_api: String,
    pub network: String,
    /// Transactions asked per page (the node answers at most 1000).
    pub limit: u32,
    /// Bodies larger than this are refused (genesis pages are hundreds of megabytes).
    pub max_page_bytes: usize,
    /// Pages downloaded ahead of the one being indexed.
    pub ahead: usize,
    /// Attempts per page before giving up, with backoff from 1 s to 30 s.
    pub attempts: u32,
}

/// Why the sync stopped.
#[derive(Debug)]
pub enum SyncError {
    Request(RequestError),
    Http(String),
    Page(PageError),
    Pipeline(PipelineError),
}

/// What a sync did.
#[derive(Debug, Clone, Copy, Default)]
pub struct Progress {
    pub pages: u64,
    pub verified: u64,
    pub written: u64,
    pub last_version: u64,
    /// Time the indexing thread spent waiting for the next page (the network's share).
    pub waiting: Duration,
    /// Time spent verifying, indexing and committing.
    pub working: Duration,
}

fn post(agent: &ureq::Agent, url: &str, body: &str, source: &Source) -> Result<Vec<u8>, SyncError> {
    let mut wait = Duration::from_secs(1);
    let mut last = String::new();
    for _ in 0..source.attempts.max(1) {
        match agent
            .post(url)
            .header("Content-Type", "application/json")
            .send(body)
        {
            Ok(mut response) => {
                return response
                    .body_mut()
                    .with_config()
                    .limit(u64::try_from(source.max_page_bytes).unwrap_or(u64::MAX))
                    .read_to_vec()
                    .map_err(|e| SyncError::Http(e.to_string()));
            }
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_secs(30));
    }
    Err(SyncError::Http(last))
}

/// Downloads checked pages from `from` until `until` (inclusive) or the ledger's top, sending
/// each one's transactions; stops at the first error or when the receiver is gone.
fn download(
    source: &Source,
    from: u64,
    until: u64,
    pages: &mpsc::SyncSender<Result<Vec<Transaction>, SyncError>>,
) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .into();
    let url = format!(
        "{}/core/stream/ledger-transactions",
        source.core_api.trim_end_matches('/')
    );
    let mut cursor = match Cursor::new(&source.network, from, source.limit, source.max_page_bytes) {
        Ok(c) => c,
        Err(e) => {
            let _ = pages.send(Err(SyncError::Request(e)));
            return;
        }
    };
    while cursor.next_version() <= until && !cursor.caught_up() {
        let page = cursor
            .request()
            .map_err(SyncError::Request)
            .and_then(|body| post(&agent, &url, &body, source))
            .and_then(|bytes| cursor.accept(&bytes).map_err(SyncError::Page));
        let stop = page.is_err();
        let page = page.map(|p| {
            p.transactions
                .into_iter()
                .filter(|t| t.state_version <= until)
                .collect()
        });
        if pages.send(page).is_err() || stop {
            return;
        }
    }
}

/// Syncs `pipeline` from where it stands up to `until` (or the top the node reports), calling
/// `report` after each page.
///
/// # Errors
/// The first of [`SyncError`]; what was committed before it stays.
pub fn follow_stream(
    pipeline: &mut Pipeline,
    source: &Source,
    until: u64,
    mut report: impl FnMut(&Progress),
) -> Result<Progress, SyncError> {
    let (send, receive) = mpsc::sync_channel(source.ahead.max(1));
    let from = pipeline.wanted_from();
    let mut progress = Progress {
        last_version: from.saturating_sub(1),
        ..Progress::default()
    };
    std::thread::scope(|scope| {
        let source = source.clone();
        scope.spawn(move || download(&source, from, until, &send));
        loop {
            let asked = Instant::now();
            let Ok(page) = receive.recv() else {
                return Ok(progress);
            };
            progress.waiting += asked.elapsed();
            let txs = page?;
            let Some(last) = txs.last().map(|t| t.state_version) else {
                return Ok(progress);
            };
            let started = Instant::now();
            let fed = pipeline.take_page(&txs).map_err(SyncError::Pipeline)?;
            progress.working += started.elapsed();
            progress.pages += 1;
            progress.verified += fed.verified as u64;
            progress.written += fed.written as u64;
            progress.last_version = last;
            report(&progress);
        }
    })
}
