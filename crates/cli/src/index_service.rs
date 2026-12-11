//! `radixd run`'s index: follows the node's ledger into radixd's own indices and serves the
//! Gateway-compatible API from them, in this process (the shape `soak_lab` measured).
//!
//! An empty index is filled first, as `[index] start` says: by default seeded from the node's own
//! database at its current version (read-only, as a RocksDB secondary; measured on mainnet:
//! 1 h 41 min, 2.2 GiB peak), or from genesis through the Core API (days on mainnet). A seed that
//! fails or is cut short leaves no cursor, so the next start seeds again; it is never followed by
//! a silent start from genesis.
//!
//! The follower keeps up with [`radixd_sync::follow_tip`] and tells the API the node's top from
//! the System API, so a quiet network is not mistaken for an index that is behind. A sync error
//! is reported and the follower starts again from the index's cursor after a pause: what was
//! committed stays, and nothing is skipped. Words are left to the caller, which holds the
//! catalog: this module only says what happened ([`Event`]).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use radix_common::network::NetworkDefinition;
use radixd_api_compat::guard::{GuardedListener, LIMITS};
use radixd_api_compat::http::{ApiState, MAX_LAG, NodeTip, router, system_now_ms};
use radixd_config::{IndexStart, Network};
use radixd_i18n::{Arg, Catalog};
use radixd_index_store::Store;

/// How often the follower asks the node again once caught up (measured: 0.1 s from the node's
/// commit to the index's, `registro-mediciones.md`, "Retraso del índice respecto a la punta").
const POLL: Duration = Duration::from_millis(200);
/// The pause after a sync error before starting again.
const RETRY: Duration = Duration::from_secs(5);
/// How long a stop waits for the follower to finish its page; past it the process exits anyway,
/// which is safe because every batch is committed atomically with its cursor.
const STOP_WAIT: Duration = Duration::from_secs(2);
/// Transactions per page (the node answers at most 1000) and the largest body accepted (genesis
/// pages are hundreds of megabytes).
const PAGE_LIMIT: u32 = 1000;
const MAX_PAGE_BYTES: usize = 2 << 30;
/// How many versions back from the node's top a seed looks for the last epoch change (what
/// `seed_lab` used on mainnet).
const SEED_EPOCH_SEARCH: u64 = 100_000;
/// Versions of the ledger the pipeline keeps in its cache.
const PIPELINE_CACHE: usize = 1 << 20;

/// Where the index reads from and serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) network: Network,
    pub(crate) dir: String,
    pub(crate) api_bind: String,
    /// The node's Core API and System API, `http://host:port`.
    pub(crate) core_api: String,
    pub(crate) system_api: String,
    /// How an empty index is filled.
    pub(crate) start: IndexStart,
    /// The node's database (`db.location/state_manager`), if its `.config` names one.
    pub(crate) node_db: Option<String>,
}

/// Why the index did not start; the node runs without it.
#[derive(Debug)]
pub(crate) enum StartError {
    /// The indices could not be opened (RocksDB's words).
    Store(String),
    /// The API address could not be taken.
    Listen(std::io::Error),
}

/// What happened since the caller last asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    /// The follower stopped on an error and will start again after [`RETRY`].
    SyncError(String),
    /// The index is empty and is being seeded from the node's database.
    Seeding { node_db: String },
    /// The seed is in, at this version, after this many seconds; following starts.
    Seeded { version: u64, seconds: u64 },
    /// The seed failed; the index stays empty and is not followed until the next start.
    SeedError { node_db: String, reason: String },
    /// The index is empty, a seed was asked for and the node's `.config` names no database.
    NoNodeDb,
}

/// The running index; dropping it stops it.
pub(crate) struct IndexService {
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<Event>>>,
    follower: Option<JoinHandle<()>>,
    store: Arc<Store>,
    api_addr: SocketAddr,
}

fn definition(network: Network) -> (NetworkDefinition, &'static str) {
    match network {
        Network::Mainnet => (NetworkDefinition::mainnet(), "mainnet"),
        Network::Stokenet => (NetworkDefinition::stokenet(), "stokenet"),
        Network::Localnet => (NetworkDefinition::localnet(), "localnet"),
    }
}

/// Opens the indices, takes the API address and starts serving and following.
///
/// # Errors
/// [`StartError`]; nothing is left running then.
pub(crate) fn start(settings: &Settings) -> Result<IndexService, StartError> {
    let addr: SocketAddr = settings
        .api_bind
        .parse()
        .map_err(|_| StartError::Listen(std::io::ErrorKind::InvalidInput.into()))?;
    let store = Arc::new(
        Store::open(Path::new(&settings.dir), false)
            .map_err(|e| StartError::Store(format!("{e:?}")))?,
    );
    // Taken here, so a busy address is reported now and not from a thread later.
    let listener = std::net::TcpListener::bind(addr).map_err(StartError::Listen)?;
    listener.set_nonblocking(true).map_err(StartError::Listen)?;
    let api_addr = listener.local_addr().map_err(StartError::Listen)?;
    let (definition, network) = definition(settings.network);
    let stop = Arc::new(AtomicBool::new(false));
    let tip = Arc::new(NodeTip::new());
    let state = Arc::new(ApiState {
        store: Arc::clone(&store),
        network: definition,
        max_lag: Some(MAX_LAG),
        now_ms: system_now_ms,
        node_tip: Some(Arc::clone(&tip)),
    });
    {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || serve(listener, state, stop));
    }
    let events = Arc::new(Mutex::new(Vec::new()));
    let source = radixd_sync::Source {
        core_api: settings.core_api.clone(),
        network: network.to_owned(),
        limit: PAGE_LIMIT,
        max_page_bytes: MAX_PAGE_BYTES,
        ahead: 4,
        attempts: 5,
        system_api: Some(settings.system_api.clone()),
    };
    let seed = match (settings.start, store.cursor()) {
        (IndexStart::Seed, Ok(None)) => Some(settings.node_db.as_ref().map(|db| Seed {
            node_db: db.clone(),
            secondary: format!("{}-seed", settings.dir.trim_end_matches('/')),
        })),
        _ => None,
    };
    let follower = {
        let (store, stop, events) = (Arc::clone(&store), Arc::clone(&stop), Arc::clone(&events));
        std::thread::spawn(move || {
            if let Some(seed) = seed
                && !fill(&store, seed.as_ref(), &events)
            {
                return;
            }
            follow(&store, &source, &tip, &stop, &events);
        })
    };
    Ok(IndexService {
        stop,
        events,
        follower: Some(follower),
        store,
        api_addr,
    })
}

/// Serves the API until `stop`.
fn serve(listener: std::net::TcpListener, state: Arc<ApiState>, stop: Arc<AtomicBool>) {
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        return;
    };
    runtime.block_on(async move {
        let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
            return;
        };
        let stopped = async move {
            while !stop.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        let guarded = GuardedListener::new(listener, LIMITS);
        let _ = axum::serve(guarded, router(state))
            .with_graceful_shutdown(stopped)
            .await;
    });
}

/// Where an empty index is seeded from, and the scratch directory of the node's secondary view.
struct Seed {
    node_db: String,
    secondary: String,
}

/// Seeds an empty index; whether following may start.
fn fill(store: &Store, seed: Option<&Seed>, events: &Mutex<Vec<Event>>) -> bool {
    let say = |e: Event| {
        events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(e);
    };
    let Some(seed) = seed else {
        say(Event::NoNodeDb);
        return false;
    };
    say(Event::Seeding {
        node_db: seed.node_db.clone(),
    });
    let started = Instant::now();
    let result = radixd_state_seed::node_db::NodeDb::open_secondary(
        Path::new(&seed.node_db),
        Path::new(&seed.secondary),
    )
    .map_err(|e| e.to_string())
    .and_then(|view| {
        radixd_state_seed::seed(&view, store, SEED_EPOCH_SEARCH).map_err(|e| format!("{e:?}"))
    });
    // The secondary's scratch files are of no use once the seed is over, whichever way.
    let _ = std::fs::remove_dir_all(&seed.secondary);
    match result {
        Ok(report) => {
            say(Event::Seeded {
                version: report.tip,
                seconds: started.elapsed().as_secs(),
            });
            true
        }
        Err(reason) => {
            say(Event::SeedError {
                node_db: seed.node_db.clone(),
                reason,
            });
            false
        }
    }
}

/// Follows the tip until `stop`, starting again from the index's cursor after each error.
fn follow(
    store: &Arc<Store>,
    source: &radixd_sync::Source,
    tip: &NodeTip,
    stop: &AtomicBool,
    events: &Mutex<Vec<Event>>,
) {
    let keep_going = || !stop.load(Ordering::Relaxed);
    let on_top = |top: radixd_sync::NodeTop| tip.record(top.top, top.target, system_now_ms());
    while keep_going() {
        let result = radixd_indexer::Pipeline::resume(Arc::clone(store), PIPELINE_CACHE)
            .map_err(|e| format!("{e:?}"))
            .and_then(|mut pipeline| {
                radixd_sync::follow_tip(&mut pipeline, source, POLL, &keep_going, &on_top, |_| {})
                    .map_err(|e| format!("{e:?}"))
            });
        if let Err(error) = result {
            if !keep_going() {
                return;
            }
            events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Event::SyncError(error));
        }
        pause(RETRY, stop);
    }
}

/// Sleeps `total`, waking early on `stop`.
fn pause(total: Duration, stop: &AtomicBool) {
    let until = Instant::now() + total;
    while !stop.load(Ordering::Relaxed) && Instant::now() < until {
        std::thread::sleep(
            Duration::from_millis(100).min(until.saturating_duration_since(Instant::now())),
        );
    }
}

impl IndexService {
    /// What happened since the last call.
    pub(crate) fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Says, in the operator's language, what happened since the last call.
    pub(crate) fn report(&self, catalog: &Catalog) {
        for event in self.take_events() {
            let text = match event {
                Event::SyncError(reason) => {
                    catalog.text("run-index-sync-error", &[("reason", Arg::Text(&reason))])
                }
                Event::Seeding { node_db } => {
                    catalog.text("run-index-seeding", &[("node", Arg::Text(&node_db))])
                }
                Event::Seeded { version, seconds } => catalog.text(
                    "run-index-seeded",
                    &[
                        ("version", Arg::Text(&version.to_string())),
                        ("minutes", Arg::Text(&seconds.div_ceil(60).to_string())),
                    ],
                ),
                Event::SeedError { node_db, reason } => catalog.text(
                    "run-index-seed-error",
                    &[
                        ("node", Arg::Text(&node_db)),
                        ("reason", Arg::Text(&reason)),
                    ],
                ),
                Event::NoNodeDb => catalog.text("run-index-no-node-db", &[]),
            };
            eprintln!("radixd: {text}");
        }
    }

    /// Where the API listens (the port chosen, if the settings said 0).
    pub(crate) fn api_addr(&self) -> SocketAddr {
        self.api_addr
    }

    /// The last version committed to the index, if any.
    pub(crate) fn indexed_version(&self) -> Option<u64> {
        self.store.cursor().ok().flatten()
    }
}

impl Drop for IndexService {
    /// Stops following and serving; waits at most [`STOP_WAIT`] for the page in hand.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(follower) = self.follower.take() {
            let until = Instant::now() + STOP_WAIT;
            while !follower.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Starts the index and its API when `[index] enabled`; on failure says why and the node runs
/// without them.
pub(crate) fn start_reported(
    config: &radixd_config::Config,
    node_config: &str,
    catalog: &Catalog,
) -> Option<IndexService> {
    if !config.index_enabled() {
        return None;
    }
    let (core_api, system_api) = radix_babylon_node_rust::node_api_urls(node_config);
    let settings = Settings {
        network: config.network,
        dir: config.index_dir().to_owned(),
        api_bind: config.index_api_bind().to_owned(),
        core_api,
        system_api,
        start: config.index_start(),
        node_db: radix_babylon_node_rust::node_db_dir(node_config),
    };
    let dir = Arg::Text(&settings.dir);
    match start(&settings) {
        Ok(index) => {
            let bind = index.api_addr().to_string();
            let version = index
                .indexed_version()
                .map_or_else(|| "0".to_owned(), |v| v.to_string());
            let args = [
                ("dir", dir),
                ("bind", Arg::Text(&bind)),
                ("version", Arg::Text(&version)),
                ("core", Arg::Text(&settings.core_api)),
            ];
            eprintln!("radixd: {}", catalog.text("run-index", &args));
            Some(index)
        }
        Err(e) => {
            let (id, reason) = match e {
                StartError::Store(r) => ("run-no-index-store", r),
                StartError::Listen(r) => ("run-no-index-api", r.to_string()),
            };
            let args = [
                ("dir", dir),
                ("bind", Arg::Text(&settings.api_bind)),
                ("reason", Arg::Text(&reason)),
            ];
            eprintln!("radixd: {}", catalog.text(id, &args));
            None
        }
    }
}

#[cfg(test)]
#[path = "index_service_tests.rs"]
mod tests;
