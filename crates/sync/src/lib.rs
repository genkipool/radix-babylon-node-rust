//! Follows a node's N10a stream (`/core/stream/ledger-transactions`) into the index. One thread
//! downloads and checks pages ahead; the caller's thread verifies, indexes and commits them in
//! order, so the network and the work overlap. Every page is checked before it is used, and a
//! refused page stops the sync instead of being skipped.
#![warn(missing_docs)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use radixd_indexer::{Pipeline, PipelineError};
use radixd_ledger_source::{Cursor, PageError, RequestError, Transaction};
use radixd_stream_client::PostError;

/// Where to read and how much at once.
#[derive(Debug, Clone)]
pub struct Source {
    /// Base URL of the node's Core API, e.g. `http://127.0.0.1:3333`.
    pub core_api: String,
    /// The network's logical name, which the node must be on, e.g. `mainnet`.
    pub network: String,
    /// Transactions asked per page (the node answers at most 1000).
    pub limit: u32,
    /// Bodies larger than this are refused (genesis pages are hundreds of megabytes).
    pub max_page_bytes: usize,
    /// Pages downloaded ahead of the one being indexed.
    pub ahead: usize,
    /// Attempts per page before giving up, with backoff from 1 s to 30 s.
    pub attempts: u32,
    /// Base URL of the node's System API, e.g. `http://127.0.0.1:3334`, read by
    /// [`follow_tip`] for the network's top (`/system/network-sync-status`); `None` leaves
    /// [`NodeTop::target`] unknown.
    pub system_api: Option<String>,
}

/// The node's ledger as the follower last saw it: the top it has committed and, when the
/// System API answers, the top it is syncing towards (the network's, as its peers report it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeTop {
    /// The last version the node has committed.
    pub top: u64,
    /// The version it is syncing towards; `None` when the System API does not tell.
    pub target: Option<u64>,
}

/// Why the sync stopped.
#[derive(Debug)]
pub enum SyncError {
    /// A request that cannot be written.
    Request(RequestError),
    /// The node could not be asked, or refused: why.
    Http(String),
    /// The node does not serve its ledger, as the official releases do not.
    NotServed,
    /// The node has pruned version `from`, the next one the index needs: it cannot go on from
    /// where it stands.
    Pruned {
        /// The version asked from.
        from: u64,
    },
    /// A page that is not what was asked.
    Page(PageError),
    /// A page that was not verified, indexed or stored.
    Pipeline(PipelineError),
}

/// What a sync did.
#[derive(Debug, Clone, Copy, Default)]
pub struct Progress {
    /// Pages taken.
    pub pages: u64,
    /// Transactions verified.
    pub verified: u64,
    /// Of them, those newly written (the rest were already in the index).
    pub written: u64,
    /// The last version taken.
    pub last_version: u64,
    /// Time the indexing thread spent waiting for the next page (the network's share).
    pub waiting: Duration,
    /// Time spent verifying, indexing and committing.
    pub working: Duration,
}

/// What the download thread hands the indexing thread.
enum Fetched {
    Page(Vec<Transaction>),
    /// Caught up: nothing new since the last page.
    Top(NodeTop),
}

/// The node's sync target from its System API, `None` if it does not answer as expected or does
/// not know it yet: a node that has just started says 0.
fn sync_target(agent: &ureq::Agent, system_api: &str) -> Option<u64> {
    let url = format!(
        "{}/system/network-sync-status",
        system_api.trim_end_matches('/')
    );
    let mut response = agent.get(&url).call().ok()?;
    let body = response
        .body_mut()
        .with_config()
        .limit(1 << 16)
        .read_to_vec()
        .ok()?;
    let json: serde_json::Value = serde_json::from_slice(&body).ok()?;
    json.get("sync_status")?
        .get("target_state_version")?
        .as_u64()
        .filter(|target| *target > 0)
}

/// Downloads checked pages from `from` until `until` (inclusive) or, without `poll`, the
/// ledger's top; with `poll`, keeps asking every `poll` once caught up, on the same
/// connection, until `keep_going` says no. Stops at the first error or when the receiver is
/// gone.
fn download(
    source: &Source,
    from: u64,
    until: u64,
    poll: Option<Duration>,
    keep_going: &(dyn Fn() -> bool + Sync),
    pages: &mpsc::SyncSender<Result<Fetched, SyncError>>,
) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .into();
    let url = radixd_stream_client::stream_url(&source.core_api);
    let post = radixd_stream_client::Post {
        agent: &agent,
        url: &url,
        attempts: source.attempts,
        max_bytes: source.max_page_bytes,
        keep_going,
    };
    let mut cursor = match Cursor::new(&source.network, from, source.limit, source.max_page_bytes) {
        Ok(c) => c,
        Err(e) => {
            let _ = pages.send(Err(SyncError::Request(e)));
            return;
        }
    };
    let mut target: Option<u64> = None;
    let mut target_read: Option<Instant> = None;
    while cursor.next_version() <= until && keep_going() {
        if cursor.caught_up() {
            let Some(poll) = poll else { return };
            if let Some(system_api) = &source.system_api
                && target_read.is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
            {
                target = sync_target(&agent, system_api);
                target_read = Some(Instant::now());
            }
            let top = NodeTop {
                top: cursor.next_version().saturating_sub(1),
                target,
            };
            if pages.send(Ok(Fetched::Top(top))).is_err() {
                return;
            }
            std::thread::sleep(poll);
        }
        let page = cursor
            .request()
            .map_err(SyncError::Request)
            .and_then(|body| {
                post.send(&body).map_err(|e| match e {
                    PostError::Pruned => SyncError::Pruned {
                        from: cursor.next_version(),
                    },
                    PostError::NotServed => SyncError::NotServed,
                    PostError::Failed(why) => SyncError::Http(why),
                })
            })
            .and_then(|bytes| cursor.accept(&bytes).map_err(SyncError::Page));
        let stop = page.is_err();
        // A stop asked during the attempts is not the node's failure: end quietly.
        if stop && !keep_going() {
            return;
        }
        let page = page.map(|p| {
            p.transactions
                .into_iter()
                .filter(|t| t.state_version <= until)
                .collect::<Vec<_>>()
        });
        let page = match page {
            // Nothing new while polling: the next turn reports the top.
            Ok(txs) if txs.is_empty() && poll.is_some() => continue,
            other => other.map(Fetched::Page),
        };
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
    report: impl FnMut(&Progress),
) -> Result<Progress, SyncError> {
    run(pipeline, source, until, None, &|| true, &|_| {}, report)
}

/// Follows the tip until `keep_going` says no: once caught up it asks the node again every
/// `poll` on the same connection, and after each answer that brings nothing new tells `on_top`
/// the node's top, so an API can tell a quiet network
/// from an index that is behind. `on_top` is only called once everything up to that top is
/// committed.
///
/// # Errors
/// The first of [`SyncError`]; what was committed before it stays.
pub fn follow_tip(
    pipeline: &mut Pipeline,
    source: &Source,
    poll: Duration,
    keep_going: &(dyn Fn() -> bool + Sync),
    on_top: &(dyn Fn(NodeTop) + Sync),
    report: impl FnMut(&Progress),
) -> Result<Progress, SyncError> {
    run(
        pipeline,
        source,
        u64::MAX,
        Some(poll),
        keep_going,
        on_top,
        report,
    )
}

fn run(
    pipeline: &mut Pipeline,
    source: &Source,
    until: u64,
    poll: Option<Duration>,
    keep_going: &(dyn Fn() -> bool + Sync),
    on_top: &(dyn Fn(NodeTop) + Sync),
    mut report: impl FnMut(&Progress),
) -> Result<Progress, SyncError> {
    let (send, receive) = mpsc::sync_channel(source.ahead.max(1));
    let from = pipeline.wanted_from();
    let mut progress = Progress {
        last_version: from.saturating_sub(1),
        ..Progress::default()
    };
    std::thread::scope(|scope| {
        // Owned here so it is dropped when this closure returns, before the scope joins the
        // downloader: a downloader blocked sending into a full channel then sees the receiver
        // gone and ends, instead of waiting forever after a pipeline error.
        let receive = receive;
        let source = source.clone();
        scope.spawn(move || download(&source, from, until, poll, keep_going, &send));
        loop {
            let asked = Instant::now();
            let Ok(fetched) = receive.recv() else {
                return Ok(progress);
            };
            progress.waiting += asked.elapsed();
            let txs = match fetched? {
                Fetched::Page(txs) => txs,
                Fetched::Top(top) => {
                    if top.top <= progress.last_version {
                        on_top(top);
                    }
                    continue;
                }
            };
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
