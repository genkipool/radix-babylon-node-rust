//! `radixd run`'s index: follows the node's ledger into radixd's own indices and serves the
//! Gateway-compatible API from them, in this process (the shape `soak_lab` measured).
//!
//! An empty index is filled first, as `[index] start` says: by default seeded from the node's own
//! database at its current version (read-only, as a RocksDB secondary; measured on mainnet:
//! 1 h 41 min, 2.2 GiB peak) in a child process, so that memory leaves with it (see
//! `index_seed.rs`), or from genesis through the Core API (days on mainnet). Until the seed is
//! in, the API answers `NotSyncedUpError`. A seed that fails or is cut short leaves no cursor,
//! so the next start deletes its rows and seeds again; it is never followed by a silent start
//! from genesis.
//!
//! The follower keeps up with [`radixd_sync::follow_tip`] and tells the API the node's top from
//! the System API, so a quiet network is not mistaken for an index that is behind. A sync error
//! is reported and the follower starts again from the index's cursor after a pause: what was
//! committed stays, and nothing is skipped. Words are left to the caller, which holds the
//! catalog: this module only says what happened ([`Event`]).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use failure::Failure;
use radix_common::network::NetworkDefinition;
use radixd_admin_core::HostRule;
use radixd_api_compat::http::{
    ApiState, MAX_LAG, NodeTip, router, system_now_ms, waiting_for_index,
};
use radixd_api_compat::tls::{Standing, TlsError};
use radixd_config::{IndexStart, Network};
use radixd_i18n::{Arg, Catalog};
use radixd_index_store::{Rows, Store};
use report::describe;
pub(crate) use report::start_reported;
use seed::{Seed, fill};
pub(crate) use seed::{Seeder, seed_child};
use tower::ServiceExt as _;

/// How often the follower asks the node again once caught up (measured: 0.1 s from the node's
/// commit to the index's, `registro-mediciones.md`, "Retraso del índice respecto a la punta").
const POLL: Duration = Duration::from_millis(200);
/// The pause after a sync error before starting again.
const RETRY: Duration = Duration::from_secs(5);
/// How long a stop waits for the follower to finish its page; past it the process exits anyway,
/// which is safe because every batch is committed atomically with its cursor.
const STOP_WAIT: Duration = Duration::from_secs(2);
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
    /// `[index] api_hosts`: the `Host` names answered besides this machine's own.
    pub(crate) api_hosts: Vec<String>,
    /// `[index] api_read_threads`: the threads the API reads the index on at most.
    pub(crate) api_read_threads: usize,
    /// The API's address for other machines, while `public_http` is on.
    pub(crate) public: Option<PublicSettings>,
    /// The node's Core API and System API, `http://host:port`.
    pub(crate) core_api: String,
    pub(crate) system_api: String,
    /// How an empty index is filled.
    pub(crate) start: IndexStart,
    /// The node's database (`db.location/state_manager`), if its `.config` names one.
    pub(crate) node_db: Option<String>,
    /// The program a seed runs in.
    pub(crate) seeder: Seeder,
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
    SyncError(Failure),
    /// The index is empty and is being seeded from the node's database.
    Seeding { node_db: String },
    /// The seed is in, at this version, after this many seconds; following starts.
    Seeded { version: u64, seconds: u64 },
    /// The seed failed; the index is not followed until the next start, which deletes
    /// whatever this seed wrote before anything else.
    SeedError { node_db: String, reason: String },
    /// The index held rows but no cursor (a seed cut short): they were deleted before
    /// seeding or following, so nothing from that earlier tip stays.
    ClearedLeftovers,
    /// The index was of another `radixd`'s format: deleted, to be filled again.
    ClearedOtherFormat,
    /// Those rows could not be deleted; the index is not followed until the next start.
    ClearError(String),
    /// The index is empty, a seed was asked for and the node's `.config` names no database.
    NoNodeDb,
    /// The seed is in but the index does not open again; not followed until the next start.
    ReopenError(String),
    /// The public address uses a new certificate from now on.
    NewCertificate,
    /// The certificate's files cannot be used; `kept` if an earlier one still answers.
    CertificateError { error: TlsError, kept: bool },
    /// The dates of the certificate in use: it is ending, over, or not good yet.
    CertificateDates(Standing),
}

/// The running index; dropping it stops it.
pub(crate) struct IndexService {
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<Event>>>,
    follower: Option<JoinHandle<()>>,
    server: Option<JoinHandle<()>>,
    /// Open from the start, or once a seed in another process is in.
    store: Arc<OnceLock<Arc<Store>>>,
    api_addr: SocketAddr,
    public_addr: Option<std::io::Result<SocketAddr>>,
}

fn definition(network: Network) -> (NetworkDefinition, &'static str) {
    let definition = match network {
        Network::Mainnet => NetworkDefinition::mainnet(),
        Network::Stokenet => NetworkDefinition::stokenet(),
        Network::Localnet => NetworkDefinition::localnet(),
    };
    (definition, network.name())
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
    let outdated = store
        .unfollow_other_format()
        .map_err(|e| StartError::Store(format!("{e:?}")))?;
    // Taken here, so a busy address is reported now and not from a thread later.
    let listener = listen(addr).map_err(StartError::Listen)?;
    let api_addr = listener.local_addr().map_err(StartError::Listen)?;
    let events = Arc::new(Mutex::new(Vec::new()));
    let (public, public_addr) = open_public(settings.public.as_ref(), &events);
    let (definition, network) = definition(settings.network);
    let stop = Arc::new(AtomicBool::new(false));
    let tip = Arc::new(NodeTip::new());
    let api = Api {
        ready: Arc::new(OnceLock::new()),
        network: definition,
        tip: Arc::clone(&tip),
        core_api: settings.core_api.clone(),
    };
    let server = {
        let (ready, stop) = (Arc::clone(&api.ready), Arc::clone(&stop));
        let hosts = HostRule::new(&settings.api_hosts);
        let read_threads = settings.api_read_threads;
        let listeners = Listeners {
            own: listener,
            public,
        };
        std::thread::spawn(move || serve(listeners, &ready, &stop, hosts, read_threads))
    };
    let source = radixd_sync::Source {
        core_api: settings.core_api.clone(),
        network: network.to_owned(),
        limit: radixd_ledger_source::MAX_LIMIT,
        max_page_bytes: radixd_ledger_source::MAX_PAGE_BYTES,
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
    let opened = Arc::new(OnceLock::new());
    if !matches!(seed, Some(Some(_))) {
        api.open(&opened, store.clone());
    }
    let follower = {
        let (opened, stop, events) = (Arc::clone(&opened), Arc::clone(&stop), Arc::clone(&events));
        let (dir, seeder) = (settings.dir.clone(), settings.seeder.clone());
        std::thread::spawn(move || {
            if !clear_leftovers(&store, outdated, &events) {
                return;
            }
            let store = match seed {
                None => store,
                Some(None) => {
                    say(&events, Event::NoNodeDb);
                    return;
                }
                Some(Some(seed)) => {
                    // The child takes the index's lock: this process lets go of it first.
                    drop(store);
                    let Some(seconds) = fill(&dir, &seed, &seeder, &stop, &events) else {
                        return;
                    };
                    let store = match Store::open(Path::new(&dir), false) {
                        Ok(store) => Arc::new(store),
                        Err(e) => {
                            say(&events, Event::ReopenError(format!("{e:?}")));
                            return;
                        }
                    };
                    let version = store.cursor().ok().flatten().unwrap_or(0);
                    api.open(&opened, Arc::clone(&store));
                    say(&events, Event::Seeded { version, seconds });
                    store
                }
            };
            follow((&store, &dir), &source, &tip, &stop, &events);
        })
    };
    Ok(IndexService {
        stop,
        events,
        follower: Some(follower),
        server: Some(server),
        store: opened,
        api_addr,
        public_addr,
    })
}

/// What the API needs to serve once the index is open.
struct Api {
    ready: Arc<OnceLock<axum::Router>>,
    network: NetworkDefinition,
    tip: Arc<NodeTip>,
    core_api: String,
}

impl Api {
    /// Serves from `store` from now on, and keeps it where the service can read it.
    fn open(&self, opened: &OnceLock<Arc<Store>>, store: Arc<Store>) {
        let state = Arc::new(ApiState {
            store: Arc::clone(&store),
            network: self.network.clone(),
            max_lag: Some(MAX_LAG),
            now_ms: system_now_ms,
            node_tip: Some(Arc::clone(&self.tip)),
            node: Some(Arc::new(CoreClient::new(&self.core_api))),
            genesis_end: std::sync::OnceLock::new(),
        });
        let _ = opened.set(store);
        let _ = self.ready.set(router(state));
    }
}

fn say(events: &Mutex<Vec<Event>>, event: Event) {
    events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(event);
}

/// Deletes the rows of an index that has no cursor; whether seeding or following may start.
fn clear_leftovers(store: &Store, outdated: bool, events: &Mutex<Vec<Event>>) -> bool {
    let event = match store.clear_unfollowed() {
        Ok(false) | Err(radixd_index_store::StoreError::AlreadyFollowing { .. }) => return true,
        Ok(true) if outdated => Event::ClearedOtherFormat,
        Ok(true) => Event::ClearedLeftovers,
        Err(e) => Event::ClearError(format!("{e:?}")),
    };
    let go_on = !matches!(event, Event::ClearError(_));
    say(events, event);
    go_on
}

/// Follows the tip until `stop`, starting again from the index's cursor after each error.
fn follow(
    (store, dir): (&Arc<Store>, &str),
    source: &radixd_sync::Source,
    tip: &NodeTip,
    stop: &AtomicBool,
    events: &Mutex<Vec<Event>>,
) {
    let keep_going = || !stop.load(Ordering::Relaxed);
    let on_top = |top: radixd_sync::NodeTop| tip.record(top.top, top.target, system_now_ms());
    let mut told = report::Told::default();
    while keep_going() {
        let result = radixd_indexer::Pipeline::resume(Arc::clone(store), PIPELINE_CACHE)
            .map_err(radixd_sync::SyncError::Pipeline)
            .and_then(|mut pipeline| {
                radixd_sync::follow_tip(&mut pipeline, source, POLL, &keep_going, &on_top, |_| {})
            });
        if let Err(error) = result {
            if !keep_going() {
                return;
            }
            let failure = Failure::of(error, dir);
            if told.due(&failure, Instant::now()) {
                say(events, Event::SyncError(failure));
            }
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
            eprintln!("radixd: {}", describe(event, catalog));
        }
    }

    /// Where the API listens (the port chosen, if the settings said 0).
    pub(crate) fn api_addr(&self) -> SocketAddr {
        self.api_addr
    }

    /// Where the API listens for other machines, or why it could not; `None` when not asked to.
    pub(crate) fn public_addr(&self) -> Option<&std::io::Result<SocketAddr>> {
        self.public_addr.as_ref()
    }

    /// The last version committed to the index, if any.
    pub(crate) fn indexed_version(&self) -> Option<u64> {
        self.store.get()?.cursor().ok().flatten()
    }
}

impl Drop for IndexService {
    /// Stops following, seeding and serving; waits at most [`STOP_WAIT`] in all for the page
    /// in hand and the requests being answered.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let until = Instant::now() + STOP_WAIT;
        for thread in [self.follower.take(), self.server.take()]
            .into_iter()
            .flatten()
        {
            while !thread.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}

#[path = "index_failure.rs"]
mod failure;

#[path = "index_report.rs"]
mod report;

#[path = "index_node.rs"]
mod node;
use node::CoreClient;

#[path = "index_serve.rs"]
mod serving;
pub(crate) use serving::PublicSettings;
use serving::{Listeners, listen, open_public, serve};

#[path = "index_seed.rs"]
mod seed;

#[cfg(test)]
#[path = "index_service_tests.rs"]
mod tests;
