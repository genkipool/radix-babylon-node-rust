//! Each client's share of this machine's work, as a bucket that fills with time and that every
//! request empties by what it cost (see [`crate::cost`]). A client is an address, and its network
//! too, so that one with a whole network of addresses does not get a share for each.
//!
//! A request is admitted while there is anything left, and its cost, known only as it ends, may
//! leave a debt; no debt is larger than a full bucket, so the longest wait is known. So that many
//! costly requests sent together are not all admitted before the first is charged, nor stand in
//! line before everyone else's, each client has [`AT_ONCE`] turns: past them its requests wait
//! for its own, and are admitted again when they get one. Memory is
//! bounded: past [`MOST`] buckets, the clients without one share a single one.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::address::{Name, network, subscriber};
use crate::cost::{Payer, Work};
use crate::turns::Turns;

/// The most buckets kept.
const MOST: usize = 1 << 16;

/// What being answered costs at least: what is not measured (reading the request, writing the
/// answer).
const AT_LEAST: Duration = Duration::from_micros(200);

/// How many of a client's requests are worked on at once: fewer than the node runs previews for
/// this API, so no client ever has them all.
const AT_ONCE: usize = 3;
const _: () = assert!(AT_ONCE < crate::http::PREVIEWS_AT_ONCE);

/// How many clients' budgets one network has.
const CLIENTS_PER_NETWORK: u32 = 4;

/// Agreeing on the encryption of its connections gets this part of a client's budget, besides it.
const CONNECTIONS_PART: u32 = 10;

/// The pause between two sweeps of a full table, each of which reads it whole.
const SWEEP_EVERY: Duration = Duration::from_secs(1);

/// A client's share: thread time per second, and how much it may save up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// Thread time a client gets each second.
    pub per_second: Duration,
    /// The most it saves up while idle, and the most it may owe.
    pub saved: Duration,
}

impl Budget {
    /// What it may spend on opening encrypted connections, apart from the rest: a client that has
    /// spent everything else is still told so.
    pub(super) fn of_connections(self) -> Self {
        Self {
            per_second: self.per_second / CONNECTIONS_PART,
            saved: self.saved / CONNECTIONS_PART,
        }
    }

    fn times(self, clients: u32) -> Self {
        Self {
            per_second: self.per_second.saturating_mul(clients),
            saved: self.saved.saturating_mul(clients),
        }
    }
}

fn nanos(time: Duration) -> i64 {
    i64::try_from(time.as_nanos()).unwrap_or(i64::MAX)
}

#[derive(Debug)]
struct Level {
    /// Nanoseconds of thread time left; below zero, owed.
    left: i64,
    /// Its clock for each [`Work`] (see [`crate::turns`]).
    clocks: [Duration; Work::KINDS],
    at: Instant,
}

#[derive(Debug)]
struct Bucket {
    budget: Budget,
    /// How many clients' budgets it is: its clocks go that much slower.
    clients: u32,
    level: Mutex<Level>,
    turns: Arc<Semaphore>,
}

impl Bucket {
    /// That of `clients`, each with `budget`.
    fn full(budget: Budget, clients: u32, now: Instant) -> Self {
        let budget = budget.times(clients);
        let left = nanos(budget.saved);
        let level = Mutex::new(Level {
            left,
            clocks: [Duration::ZERO; Work::KINDS],
            at: now,
        });
        let turns = Arc::new(Semaphore::new(AT_ONCE));
        Self {
            budget,
            clients,
            level,
            turns,
        }
    }

    fn level(&self) -> MutexGuard<'_, Level> {
        self.level.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The level at `now`, with what time has given back since it was last looked at.
    fn filled(&self, now: Instant) -> MutexGuard<'_, Level> {
        let mut level = self.level();
        let passed = now.saturating_duration_since(level.at);
        let given = passed.as_nanos() * self.budget.per_second.as_nanos() / 1_000_000_000;
        let given = i64::try_from(given).unwrap_or(i64::MAX);
        level.left = level
            .left
            .saturating_add(given)
            .min(nanos(self.budget.saved));
        level.at = level.at.max(now);
        level
    }

    /// How long until there is something left; `None` when there is.
    fn wait(&self, now: Instant) -> Option<Duration> {
        let left = self.filled(now).left;
        if left > 0 {
            return None;
        }
        let owed = u128::from(left.unsigned_abs()) + 1;
        let per_second = self.budget.per_second.as_nanos().max(1);
        let wait = (owed * 1_000_000_000).div_ceil(per_second);
        Some(Duration::from_nanos(
            u64::try_from(wait).unwrap_or(u64::MAX),
        ))
    }

    /// Charges `spent`, and puts its clock for `work` on by it.
    fn spend(&self, work: Work, spent: Duration, now: Instant) {
        let mut level = self.take(spent, now);
        let clock = &mut level.clocks[work as usize];
        *clock = clock.saturating_add(spent / self.clients.max(1));
    }

    fn take(&self, spent: Duration, now: Instant) -> MutexGuard<'_, Level> {
        let mut level = self.filled(now);
        level.left = level
            .left
            .saturating_sub(nanos(spent))
            .max(-nanos(self.budget.saved));
        level
    }

    fn clock(&self, work: Work) -> Duration {
        self.level().clocks[work as usize]
    }

    fn begins(&self, work: Work, start: Duration) {
        let clock = &mut self.level().clocks[work as usize];
        *clock = start.max(*clock);
    }

    /// Whether forgetting it changes nothing: full, and no request will still charge it.
    fn is_idle(self: &Arc<Self>, now: Instant) -> bool {
        Arc::strong_count(self) == 1 && self.filled(now).left == nanos(self.budget.saved)
    }
}

/// What an address is charged to: the subscriber it is of, and its network.
fn charged_to(address: IpAddr) -> [Name; 2] {
    let own = subscriber(address);
    let whole = if own.is_ipv4() { 32 } else { 64 };
    [(own, whole), network(own)]
}

#[derive(Debug)]
struct Table {
    buckets: HashMap<Name, Arc<Bucket>>,
    swept: Option<Instant>,
}

/// Every client's budget.
#[derive(Debug)]
pub(super) struct Budgets {
    budget: Budget,
    reads: Arc<Turns>,
    most: usize,
    table: Mutex<Table>,
    /// Whoever came when the table was full.
    others: Mutex<Option<Arc<Bucket>>>,
}

/// The buckets one client's request is charged to, its own first, and its turn. Whatever is
/// charged keeps the account, so the turn lasts until the work ends, also when the client is gone.
#[derive(Debug)]
pub(super) struct Account {
    buckets: [Arc<Bucket>; 2],
    turn: Option<OwnedSemaphorePermit>,
    reads: Arc<Turns>,
}

impl Account {
    /// How long until every bucket has something left; `None` when they have.
    fn wait(&self, now: Instant) -> Option<Duration> {
        self.buckets.iter().filter_map(|b| b.wait(now)).max()
    }

    /// The account once its client has a turn; or how long that client has to wait, if by then
    /// its other requests have spent what it had.
    pub(super) async fn in_turn(mut self) -> Result<Self, Duration> {
        let turns = Arc::clone(&self.buckets[0].turns);
        self.turn = turns.acquire_owned().await.ok();
        self.wait(Instant::now()).map_or(Ok(self), Err)
    }
}

impl Payer for Account {
    fn pay(&self, work: Work, spent: Duration) {
        let now = Instant::now();
        for bucket in &self.buckets {
            bucket.spend(work, spent, now);
        }
    }

    /// The client's, or its network's if that is ahead.
    fn clock(&self, work: Work) -> Duration {
        let [own, network] = &self.buckets;
        own.clock(work).max(network.clock(work))
    }

    fn begins(&self, work: Work, start: Duration) {
        for bucket in &self.buckets {
            bucket.begins(work, start);
        }
    }

    fn reads(&self) -> Arc<Turns> {
        Arc::clone(&self.reads)
    }
}

impl Budgets {
    /// A `budget` for each client, whose reads take turns at `reads`.
    pub(super) fn new(budget: Budget, reads: Arc<Turns>) -> Self {
        Self::keeping(budget, reads, MOST)
    }

    fn keeping(budget: Budget, reads: Arc<Turns>, most: usize) -> Self {
        Self {
            budget,
            reads,
            most,
            table: Mutex::new(Table {
                buckets: HashMap::new(),
                swept: None,
            }),
            others: Mutex::new(None),
        }
    }

    /// The account of a client that may be answered at `now`, already charged with the least a
    /// request costs; or how long it has to wait.
    pub(super) fn admit(&self, client: IpAddr, now: Instant) -> Result<Account, Duration> {
        let [own, network] = charged_to(client);
        let account = Account {
            buckets: [
                self.bucket(own, 1, now),
                self.bucket(network, CLIENTS_PER_NETWORK, now),
            ],
            turn: None,
            reads: Arc::clone(&self.reads),
        };
        if let Some(wait) = account.wait(now) {
            return Err(wait);
        }
        for bucket in &account.buckets {
            drop(bucket.take(AT_LEAST, now));
        }
        Ok(account)
    }

    fn bucket(&self, name: Name, clients: u32, now: Instant) -> Arc<Bucket> {
        let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(bucket) = table.buckets.get(&name) {
            return Arc::clone(bucket);
        }
        if table.buckets.len() >= self.most {
            let due = |at| now.saturating_duration_since(at) >= SWEEP_EVERY;
            if table.swept.is_none_or(due) {
                table.buckets.retain(|_, bucket| !bucket.is_idle(now));
                table.swept = Some(now);
            }
        }
        if table.buckets.len() >= self.most {
            drop(table);
            return self.others(now);
        }
        let bucket = Arc::new(Bucket::full(self.budget, clients, now));
        table.buckets.insert(name, Arc::clone(&bucket));
        bucket
    }

    /// The one bucket, a network's, of the clients that found the table full.
    fn others(&self, now: Instant) -> Arc<Bucket> {
        let mut others = self.others.lock().unwrap_or_else(PoisonError::into_inner);
        let shared = || Arc::new(Bucket::full(self.budget, CLIENTS_PER_NETWORK, now));
        Arc::clone(others.get_or_insert_with(shared))
    }
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
