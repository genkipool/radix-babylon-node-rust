//! The index of `radixd run` once started: filled, however long that takes, and then followed.
//!
//! What can pass by itself is tried again by itself. `radixd run` starts the index before the
//! node, so on a new node there is no database yet, or no epoch in it: the seed waits for them.
//! A seed that fails (no memory, a full disk) is tried again after a pause that grows, since
//! each try on mainnet reads the whole node. A seeded index the node has pruned past is emptied
//! and seeded again.

use radixd_api_compat::http::CoreApi as _;
use radixd_index_store::StoreError;

use super::seed::{Filled, Reason, fill};
use super::*;
use crate::pauses::Pauses;

/// The first pause and the longest while the node has nothing to fill the index from.
const WAITS: (Duration, Duration) = if cfg!(test) {
    (Duration::from_millis(50), Duration::from_millis(200))
} else {
    (Duration::from_secs(5), Duration::from_secs(60))
};
/// The first pause and the longest after a failure.
const MENDS: (Duration, Duration) = if cfg!(test) {
    (Duration::from_millis(300), Duration::from_secs(1))
} else {
    (Duration::from_secs(60), Duration::from_secs(6 * 3600))
};

/// How long a node that does not answer is waited for before the index is filled: one that is
/// starting takes minutes to open its Core API, and only then says whether it feeds an index.
const NODE_STARTS: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(300)
};
/// The status of a node without the route asked for.
const NO_SUCH_ROUTE: u16 = 404;
/// How long the node has to answer that.
const NODE_ANSWERS: Duration = Duration::from_secs(5);

/// What the index's thread works with.
pub(super) struct Life {
    pub(super) dir: String,
    pub(super) seeder: Seeder,
    pub(super) source: radixd_sync::Source,
    pub(super) api: Api,
    /// How to fill the index from the node's database, if it may be.
    pub(super) seed: Option<Seed>,
    pub(super) tip: Arc<NodeTip>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) events: Arc<Mutex<Vec<Event>>>,
}

/// Whose rows an index without a cursor holds, if any.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Leftovers {
    /// A seed's that was cut short.
    CutShort,
    /// Another format's.
    OtherFormat,
    /// Those of an index the node has pruned past, which was told already.
    Pruned,
}

impl Life {
    /// Fills the index if it is `empty` (and to be seeded), and follows the node until the stop,
    /// filling it again if the node prunes past it.
    pub(super) fn live(&self, store: Arc<Store>, outdated: bool, empty: bool) {
        let left = if outdated {
            Leftovers::OtherFormat
        } else {
            Leftovers::CutShort
        };
        let first = match &self.seed {
            Some(seed) if empty => self.filled(store, left, seed),
            _ => self.cleared(store, left),
        };
        let Some(mut store) = first else { return };
        if empty && self.seed.is_none() {
            return say(&self.events, Event::NoNodeDb);
        }
        let mut again = true;
        while let Some((seed, version)) = self.follow(&store, again) {
            let dir = self.dir.clone();
            say(&self.events, Event::Refilling { version, dir });
            let Some(filled) = self.refilled(store, seed) else {
                return;
            };
            store = filled;
            // Pruned past once more before it keeps up, another filling would end the same.
            again = false;
        }
    }

    /// Deletes what an index without a cursor holds, however many tries it takes; `None` on the
    /// stop.
    fn cleared(&self, store: Arc<Store>, left: Leftovers) -> Option<Arc<Store>> {
        let mut mends = Pauses::new(MENDS);
        while let Err(reason) = self.clear_leftovers(&store, left) {
            self.mend(&mut mends, |again| Event::ClearError { reason, again });
            if self.stopped() {
                return None;
            }
        }
        Some(store)
    }

    /// Empties the index and fills it again; `None` on the stop.
    fn refilled(&self, store: Arc<Store>, seed: &Seed) -> Option<Arc<Store>> {
        self.api.close();
        // The requests in hand end first: the child could not open an index they hold.
        while Arc::strong_count(&store) > 1 {
            if self.stopped() {
                return None;
            }
            pause(Duration::from_millis(100), &self.stop);
        }
        let mut mends = Pauses::new(MENDS);
        while let Err(e) = store.unfollow() {
            let reason = e.to_string();
            self.mend(&mut mends, |again| Event::ClearError { reason, again });
            if self.stopped() {
                return None;
            }
        }
        self.filled(store, Leftovers::Pruned, seed)
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Says a failure with the pause that follows it, and makes that pause.
    fn mend(&self, mends: &mut Pauses, event: impl FnOnce(Duration) -> Event) {
        let again = mends.take();
        say(&self.events, event(again));
        pause(again, &self.stop);
    }

    /// Whether the node serves its ledger to an index, asked again until `until` while it does
    /// not answer. An official node answers that it has no such route: an index filled from its
    /// database, hours on mainnet, would never follow it. One still silent by then is taken for
    /// one that does.
    fn feeds(&self, until: Instant) -> bool {
        let node = CoreClient::new(&self.source.core_api);
        while !self.stopped() {
            match node.post(radixd_ledger_source::STREAM_PATH, b"{}", NODE_ANSWERS) {
                Ok((status, _)) => return status != NO_SUCH_ROUTE,
                Err(_) if Instant::now() >= until => return true,
                Err(_) => pause(Duration::from_secs(1).min(NODE_STARTS / 3), &self.stop),
            }
        }
        true
    }

    /// Seeds the empty index until it is in, serves from it and gives it; `None` on the stop.
    fn filled(&self, store: Arc<Store>, mut left: Leftovers, seed: &Seed) -> Option<Arc<Store>> {
        let mut held = Some(store);
        let mut took = None;
        let mut waiting = false;
        let mut unfed = false;
        let starts = Instant::now() + NODE_STARTS;
        let (mut waits, mut mends) = (Pauses::new(WAITS), Pauses::new(MENDS));
        while !self.stopped() {
            let open = held.take().map_or_else(
                || Store::open(Path::new(&self.dir), false).map(Arc::new),
                Ok,
            );
            let store = match open.and_then(|store| Ok((store.cursor()?, store))) {
                Ok((None, store)) => store,
                Ok((Some(version), store)) => {
                    self.api.open(Arc::clone(&store));
                    if let Some(seconds) = took {
                        say(&self.events, Event::Seeded { version, seconds });
                    }
                    return Some(store);
                }
                Err(e) => {
                    let reason = e.to_string();
                    self.mend(&mut mends, |again| Event::ReopenError { reason, again });
                    continue;
                }
            };
            if took.take().is_some() {
                // A child that says it is done and left no version: never seeded in a tight loop.
                let node_db = seed.node_db.clone();
                let reason = Reason::Said("NoCursor".to_owned());
                self.mend(&mut mends, |again| Event::SeedError {
                    node_db,
                    reason,
                    again,
                });
                continue;
            }
            if let Err(reason) = self.clear_leftovers(&store, left) {
                self.mend(&mut mends, |again| Event::ClearError { reason, again });
                continue;
            }
            left = Leftovers::CutShort;
            // The child takes the index's lock: this process lets go of it first.
            drop(store);
            if !self.feeds(starts) {
                if !std::mem::replace(&mut unfed, true) {
                    let node = self.source.core_api.clone();
                    say(&self.events, Event::NotFed { node });
                }
                pause(waits.take(), &self.stop);
                continue;
            }
            let every = (self.dir.as_str(), seed::STILL);
            match fill(every, seed, &self.seeder, &self.stop, &self.events) {
                Filled::Done(seconds) => took = Some(seconds),
                Filled::Stopped => return None,
                Filled::TooSoon => {
                    if !std::mem::replace(&mut waiting, true) {
                        let node_db = seed.node_db.clone();
                        say(&self.events, Event::Waiting { node_db });
                    }
                    pause(waits.take(), &self.stop);
                }
                Filled::Failed(reason) => {
                    waiting = false;
                    let node_db = seed.node_db.clone();
                    self.mend(&mut mends, |again| Event::SeedError {
                        node_db,
                        reason,
                        again,
                    });
                }
            }
        }
        None
    }

    /// Deletes the rows of an index that has no cursor, saying so.
    fn clear_leftovers(&self, store: &Store, left: Leftovers) -> Result<(), String> {
        match store.clear_unfollowed() {
            Ok(false) | Err(StoreError::AlreadyFollowing { .. }) => {}
            Ok(true) => match left {
                Leftovers::CutShort => say(&self.events, Event::ClearedLeftovers),
                Leftovers::OtherFormat => say(&self.events, Event::ClearedOtherFormat),
                Leftovers::Pruned => {}
            },
            Err(e) => return Err(e.to_string()),
        }
        Ok(())
    }

    /// How to fill `store` again, if it may be emptied without asking: it came from a seed, and
    /// can come from one again.
    fn refill(&self, store: &Store) -> Option<&Seed> {
        let seeded = radixd_indexer::seeded_at(store).is_ok_and(|version| version > 0);
        self.seed.as_ref().filter(|_| seeded)
    }

    /// Follows the tip, starting again from the index's cursor after each error: until the stop
    /// (`None`), or until the node has pruned the version it gives, the next one the index needs,
    /// and the index is to be filled again. That is so if `again`, or once it has kept up.
    fn follow(&self, store: &Arc<Store>, again: bool) -> Option<(&Seed, u64)> {
        let events = &self.events;
        let keep_going = || !self.stopped();
        let telling = Mutex::new(telling::Telling::default());
        let telling = || telling.lock().unwrap_or_else(PoisonError::into_inner);
        let again = AtomicBool::new(again);
        let on_top = |top| {
            again.store(true, Ordering::Relaxed);
            keeps_up(top, Instant::now(), &self.tip, &mut telling(), events);
        };
        let on_page = |progress: &radixd_sync::Progress| {
            catches_up(
                progress.last_version,
                Instant::now(),
                &mut telling(),
                events,
            );
        };
        while keep_going() {
            let result = radixd_indexer::Pipeline::resume(Arc::clone(store), PIPELINE_CACHE)
                .map_err(radixd_sync::SyncError::Pipeline)
                .and_then(|mut pipeline| {
                    let source = &self.source;
                    radixd_sync::follow_tip(
                        &mut pipeline,
                        source,
                        POLL,
                        &keep_going,
                        &on_top,
                        on_page,
                    )
                });
            if let Err(error) = result {
                if !keep_going() {
                    return None;
                }
                let mut failure = Failure::of(error, &self.dir);
                if let Failure::Pruned { version, dir } = &failure
                    && let Some(seed) = self.refill(store)
                {
                    if again.load(Ordering::Relaxed) {
                        return Some((seed, *version));
                    }
                    failure = Failure::Overtaken {
                        version: *version,
                        dir: dir.clone(),
                    };
                }
                if telling().stopped(&failure, Instant::now()) {
                    say(events, Event::SyncError(failure));
                }
            }
            pause(RETRY, &self.stop);
        }
        None
    }
}

/// The index has all the node has: the API is told the node's top, and the operator once it lasts.
pub(super) fn keeps_up(
    top: radixd_sync::NodeTop,
    now: Instant,
    tip: &NodeTip,
    telling: &mut telling::Telling,
    events: &Mutex<Vec<Event>>,
) {
    tip.record(top.top, top.target, system_now_ms());
    if telling.in_step(now) {
        say(events, Event::InStep { version: top.top });
    }
}

/// The index took a page up to `version` at `now`: says how it advances, when it is time to.
pub(super) fn catches_up(
    version: u64,
    now: Instant,
    telling: &mut telling::Telling,
    events: &Mutex<Vec<Event>>,
) {
    if let Some(rate) = telling.behind(version, now) {
        say(events, Event::CatchingUp { version, rate });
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
