//! The index of `radixd run` once started: filled, however long that takes, and then followed.
//!
//! What can pass by itself is tried again by itself. `radixd run` starts the index before the
//! node, so on a new node there is no database yet, or no epoch in it: the seed waits for them.
//! A seed that fails (no memory, a full disk) is tried again after a pause that grows, since
//! each try on mainnet reads the whole node.

use radixd_index_store::StoreError;

use super::seed::{Filled, Reason, fill};
use super::*;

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

/// Pauses that double up to a longest one.
struct Pauses {
    next: Duration,
    longest: Duration,
}

impl Pauses {
    const fn new((next, longest): (Duration, Duration)) -> Self {
        Self { next, longest }
    }

    /// The pause to make now; the one after it is twice as long.
    fn take(&mut self) -> Duration {
        let now = self.next;
        self.next = (now * 2).min(self.longest);
        now
    }
}

/// What the index's thread works with.
pub(super) struct Life {
    pub(super) dir: String,
    pub(super) seeder: Seeder,
    pub(super) source: radixd_sync::Source,
    pub(super) api: Api,
    pub(super) opened: Arc<OnceLock<Arc<Store>>>,
    pub(super) tip: Arc<NodeTip>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) events: Arc<Mutex<Vec<Event>>>,
}

impl Life {
    /// Fills the index if `seed` says so (`Some(None)`: it should be, and there is nothing to
    /// fill it from), and follows the node until the stop.
    pub(super) fn live(&self, store: Arc<Store>, outdated: bool, seed: Option<Option<Seed>>) {
        let store = match seed {
            Some(Some(seed)) => match self.filled(store, outdated, &seed) {
                Some(store) => store,
                None => return,
            },
            other => {
                let mut mends = Pauses::new(MENDS);
                while let Err(reason) = self.clear_leftovers(&store, outdated) {
                    self.mend(&mut mends, |again| Event::ClearError { reason, again });
                    if self.stopped() {
                        return;
                    }
                }
                if other.is_some() {
                    say(&self.events, Event::NoNodeDb);
                    return;
                }
                store
            }
        };
        self.follow(&store);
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

    /// Seeds the empty index until it is in, serves from it and gives it; `None` on the stop.
    fn filled(&self, store: Arc<Store>, mut outdated: bool, seed: &Seed) -> Option<Arc<Store>> {
        let mut held = Some(store);
        let mut took = None;
        let mut waiting = false;
        let (mut waits, mut mends) = (Pauses::new(WAITS), Pauses::new(MENDS));
        while !self.stopped() {
            let open = held.take().map_or_else(
                || Store::open(Path::new(&self.dir), false).map(Arc::new),
                Ok,
            );
            let store = match open.and_then(|store| Ok((store.cursor()?, store))) {
                Ok((None, store)) => store,
                Ok((Some(version), store)) => {
                    self.api.open(&self.opened, Arc::clone(&store));
                    if let Some(seconds) = took {
                        say(&self.events, Event::Seeded { version, seconds });
                    }
                    return Some(store);
                }
                Err(e) => {
                    let reason = format!("{e:?}");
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
            if let Err(reason) = self.clear_leftovers(&store, outdated) {
                self.mend(&mut mends, |again| Event::ClearError { reason, again });
                continue;
            }
            outdated = false;
            // The child takes the index's lock: this process lets go of it first.
            drop(store);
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
    fn clear_leftovers(&self, store: &Store, outdated: bool) -> Result<(), String> {
        match store.clear_unfollowed() {
            Ok(false) | Err(StoreError::AlreadyFollowing { .. }) => {}
            Ok(true) if outdated => say(&self.events, Event::ClearedOtherFormat),
            Ok(true) => say(&self.events, Event::ClearedLeftovers),
            Err(e) => return Err(format!("{e:?}")),
        }
        Ok(())
    }

    /// Follows the tip until the stop, starting again from the index's cursor after each error.
    fn follow(&self, store: &Arc<Store>) {
        let events = &self.events;
        let keep_going = || !self.stopped();
        let telling = Mutex::new(telling::Telling::default());
        let telling = || telling.lock().unwrap_or_else(PoisonError::into_inner);
        let on_top = |top| keeps_up(top, Instant::now(), &self.tip, &mut telling(), events);
        let on_page = |progress: &radixd_sync::Progress| {
            let version = progress.last_version;
            if let Some(rate) = telling().behind(version, Instant::now()) {
                say(events, Event::CatchingUp { version, rate });
            }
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
                    return;
                }
                let failure = Failure::of(error, &self.dir);
                if telling().stopped(&failure, Instant::now()) {
                    say(events, Event::SyncError(failure));
                }
            }
            pause(RETRY, &self.stop);
        }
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

/// Sleeps `total`, waking early on `stop`.
fn pause(total: Duration, stop: &AtomicBool) {
    let until = Instant::now() + total;
    while !stop.load(Ordering::Relaxed) && Instant::now() < until {
        std::thread::sleep(
            Duration::from_millis(100).min(until.saturating_duration_since(Instant::now())),
        );
    }
}

#[test]
fn pauses_double_up_to_the_longest() {
    let second = Duration::from_secs(1);
    let mut pauses = Pauses::new((second * 5, second * 60));
    let taken: Vec<u64> = (0..6).map(|_| pauses.take().as_secs()).collect();
    assert_eq!(taken, [5, 10, 20, 40, 60, 60]);
}
