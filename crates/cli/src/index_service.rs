//! `radixd run`'s index: follows the node's ledger into radixd's own indices and serves the
//! Gateway-compatible API from them, in this process (the shape `soak_lab` measured).
//!
//! An empty index is filled first, as `[index] start` says: by default seeded from the node's own
//! database at its current version (read-only, as a RocksDB secondary; measured on mainnet:
//! 1 h 41 min, 2.2 GiB peak) in a child process, so that memory leaves with it (see
//! `index_seed.rs`), or from genesis through the Core API (days on mainnet). Until the seed is
//! in, the API answers `NotSyncedUpError`. A seed that fails or is cut short leaves no cursor: its
//! rows are deleted and it is tried again, by itself (see `index_life.rs`); it is never followed
//! by a silent start from genesis. A seeded index the node has pruned past is emptied and seeded
//! again the same way.
//!
//! The follower keeps up with [`radixd_sync::follow_tip`] and tells the API the node's top from
//! the System API, so a quiet network is not mistaken for an index that is behind. A sync error
//! is reported and the follower starts again from the index's cursor after a pause: what was
//! committed stays, and nothing is skipped. Words are left to the caller, which holds the
//! catalog: this module only says what happened ([`Event`]).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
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
pub(crate) use report::start_reported;
use seed::Seed;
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

/// The running index; dropping it stops it.
pub(crate) struct IndexService {
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<Event>>>,
    follower: Option<JoinHandle<()>>,
    server: Option<JoinHandle<()>>,
    /// Open from the start, or once a seed in another process is in.
    door: Arc<Door>,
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
        door: Arc::new(Door::default()),
        network: definition,
        tip: Arc::clone(&tip),
        core_api: settings.core_api.clone(),
    };
    let server = {
        let (ready, stop, events) = (
            Arc::clone(&api.door),
            Arc::clone(&stop),
            Arc::clone(&events),
        );
        let hosts = HostRule::new(&settings.api_hosts);
        let read_threads = settings.api_read_threads;
        let listeners = Listeners {
            own: listener,
            public,
        };
        std::thread::spawn(move || serve(listeners, &ready, &stop, hosts, read_threads, &events))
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
    let seeds = settings.start == IndexStart::Seed;
    let empty = seeds && store.cursor() == Ok(None);
    let node_db = settings.node_db.as_ref().filter(|_| seeds);
    let seed = node_db.map(|db| Seed {
        node_db: db.clone(),
        secondary: format!("{}-seed", settings.dir.trim_end_matches('/')),
    });
    if !(empty && seed.is_some()) {
        api.open(Arc::clone(&store));
    }
    let door = Arc::clone(&api.door);
    let life = Life {
        dir: settings.dir.clone(),
        seeder: settings.seeder.clone(),
        source,
        api,
        seed,
        tip,
        stop: Arc::clone(&stop),
        events: Arc::clone(&events),
    };
    let follower = std::thread::spawn(move || life.live(store, outdated, empty));
    Ok(IndexService {
        stop,
        events,
        follower: Some(follower),
        server: Some(server),
        door,
        api_addr,
        public_addr,
    })
}

/// The index while it is open, for the API and the service to read; closed while it is filled.
#[derive(Default)]
struct Door(RwLock<Option<(Arc<Store>, axum::Router)>>);

impl Door {
    fn set(&self, open: Option<(Arc<Store>, axum::Router)>) {
        let before = std::mem::replace(
            &mut *self.0.write().unwrap_or_else(PoisonError::into_inner),
            open,
        );
        // Out of the lock: closing the database may take a while.
        drop(before);
    }

    fn store(&self) -> Option<Arc<Store>> {
        let open = self.0.read().unwrap_or_else(PoisonError::into_inner);
        open.as_ref().map(|(store, _)| Arc::clone(store))
    }

    fn routes(&self) -> Option<axum::Router> {
        let open = self.0.read().unwrap_or_else(PoisonError::into_inner);
        open.as_ref().map(|(_, routes)| routes.clone())
    }
}

/// What the API needs to serve once the index is open.
struct Api {
    door: Arc<Door>,
    network: NetworkDefinition,
    tip: Arc<NodeTip>,
    core_api: String,
}

impl Api {
    /// Serves from `store` from now on, and keeps it where the service can read it.
    fn open(&self, store: Arc<Store>) {
        let state = Arc::new(ApiState {
            store: Arc::clone(&store),
            network: self.network.clone(),
            max_lag: Some(MAX_LAG),
            now_ms: system_now_ms,
            node_tip: Some(Arc::clone(&self.tip)),
            node: Some(Arc::new(CoreClient::new(&self.core_api))),
            genesis_end: std::sync::OnceLock::new(),
        });
        self.door.set(Some((store, router(state))));
    }

    /// Lets go of the index: until it is open again, the API answers `NotSyncedUpError`.
    fn close(&self) {
        self.door.set(None);
    }
}

fn say(events: &Mutex<Vec<Event>>, event: Event) {
    events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(event);
}

impl IndexService {
    /// Stops it, as dropping it does.
    pub(crate) fn stop(self) {
        drop(self);
    }

    /// What happened since the last call.
    pub(crate) fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Says, in the operator's language, what happened since the last call.
    pub(crate) fn report(&self, catalog: &Catalog) {
        report::tell_all(self.take_events(), catalog);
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
        self.store()?.cursor().ok().flatten()
    }

    /// The index, while it is open; it cannot be emptied while this is held.
    fn store(&self) -> Option<Arc<Store>> {
        self.door.store()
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

#[path = "index_event.rs"]
mod event;
pub(crate) use event::Event;

#[path = "index_failure.rs"]
mod failure;

#[path = "index_life.rs"]
mod life;
use life::Life;

#[path = "index_report.rs"]
mod report;

#[path = "index_telling.rs"]
mod telling;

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
