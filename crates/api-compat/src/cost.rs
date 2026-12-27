//! What a request costs this machine, measured and not estimated: the time its reads and its
//! questions to the node keep a thread. Whoever pays for the request (its client's budget, when
//! the API is public) is charged as each piece of work ends, also when the client is gone before
//! the answer. Without a payer, as for this machine's own clients, nothing is measured.

use std::future::Future;
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::turns::{Turn, Turns, turn};

/// The longest a request waits for turns, all of its waits together; past it the machine has more
/// to do than it can, and the request is refused instead of kept.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// What a client may have used lately without going behind those who have used nothing: what
/// someone who looks at pages uses. Else a crowd of newcomers would all go before whoever was
/// already here, until each had used as much.
const OCCASIONAL: Duration = Duration::from_millis(100);

/// What a request's work is done with. Each has its own turns, given to whoever has used least of
/// that same thing: a client that only reads is not behind one that only runs previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Work {
    Reads,
    Transactions,
    Previews,
    Submissions,
    Lookups,
    Connections,
}

impl Work {
    /// How many kinds there are.
    pub(crate) const KINDS: usize = Self::Connections as usize + 1;

    /// What the node is expected to take to answer a question of `bytes`. A preview takes it
    /// longer the longer its manifest is (64 ms for 15 KB, measured), so that a short one does not
    /// wait for the long ones of clients that have not paid yet.
    pub(crate) const fn expected(self, bytes: usize) -> Duration {
        match self {
            Self::Previews => Duration::from_micros((bytes as u64).saturating_mul(4)),
            _ => Duration::ZERO,
        }
    }
}

/// Who a request's work is charged to.
pub(crate) trait Payer: Send + Sync {
    fn pay(&self, work: Work, spent: Duration);
    /// What it has paid lately for `work`: past [`OCCASIONAL`], who has paid less goes first.
    fn lately(&self, work: Work) -> Duration;
    /// The threads its reads take turns at.
    fn reads(&self) -> Arc<Turns>;
}

/// A request's payer, and what the request has cost so far, of each [`Work`].
struct Costs {
    payer: Arc<dyn Payer>,
    nanos: [AtomicU64; Work::KINDS],
}

impl Costs {
    fn of(payer: Arc<dyn Payer>) -> Arc<Self> {
        let nanos = Default::default();
        Arc::new(Self { payer, nanos })
    }

    fn pay(&self, work: Work, spent: Duration) {
        let nanos = u64::try_from(spent.as_nanos()).unwrap_or(u64::MAX);
        self.nanos[work as usize].fetch_add(nanos, Ordering::Relaxed);
        self.payer.pay(work, spent);
    }

    /// What puts the request in its place for `work`: what its client has used past what is
    /// occasional, and what the request itself has: a long one lets the short ones by.
    fn weight(&self, work: Work) -> Duration {
        let own = Duration::from_nanos(self.nanos[work as usize].load(Ordering::Relaxed));
        let lately = self.payer.lately(work).saturating_sub(OCCASIONAL);
        lately.saturating_add(own)
    }
}

/// The costs of the request answered here, and how long it has waited for turns.
struct Paying {
    costs: Arc<Costs>,
    waited: Mutex<Duration>,
}

impl Paying {
    fn waited(&self, more: Duration) -> Duration {
        let mut waited = self.waited.lock().unwrap_or_else(PoisonError::into_inner);
        *waited = waited.saturating_add(more);
        *waited
    }
}

tokio::task_local! {
    static PAYING: Paying;
}

/// The costs of the request answered here, if someone pays for them.
fn costs() -> Option<Arc<Costs>> {
    PAYING.try_with(|paying| Arc::clone(&paying.costs)).ok()
}

/// `answer`, whose measured work `payer` pays.
pub(crate) async fn paid_by<F: Future>(payer: Arc<dyn Payer>, answer: F) -> F::Output {
    counted_in(Costs::of(payer), answer).await
}

async fn counted_in<F: Future>(costs: Arc<Costs>, answer: F) -> F::Output {
    let waited = Mutex::default();
    PAYING.scope(Paying { costs, waited }, answer).await
}

/// `answer`, to be run as a task of its own, paid by whoever pays for the request answered here;
/// what it waits for turns is counted apart.
pub(crate) fn still_paid<F>(answer: F) -> impl Future<Output = F::Output> + Send + 'static
where
    F: Future + Send + 'static,
    F::Output: Send,
{
    let costs = costs();
    async move {
        match costs {
            Some(costs) => counted_in(costs, answer).await,
            None => answer.await,
        }
    }
}

/// The request has waited [`LONGEST_WAIT`] for its turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Busy;

/// A turn at `turns` for the request answered here, once whoever has used less of them lately has
/// had theirs; it is `expected` to take that long. This machine's own clients, without a payer,
/// go before everyone.
pub(crate) async fn turn_at<T: Deref<Target = Turns>>(
    turns: T,
    expected: Duration,
) -> Result<Turn<T>, Busy> {
    let waited = PAYING.try_with(|paying| paying.waited(Duration::ZERO));
    let longest = LONGEST_WAIT.saturating_sub(waited.unwrap_or_default());
    let (costs, work) = (costs(), turns.work());
    let weight = move || {
        let weight = costs.as_ref().map(|costs| costs.weight(work));
        weight.map_or(Duration::ZERO, |weight| weight.saturating_add(expected))
    };
    let from = tokio::time::Instant::now();
    // A turn that is free is taken also when there is no time left to wait.
    let turn = tokio::time::timeout(longest, turn(turns, Box::new(weight))).await;
    // Without a payer nothing is counted.
    let _ = PAYING.try_with(|paying| paying.waited(from.elapsed()));
    turn.map_err(|_| Busy)
}

/// The turn at a thread for a read of the request answered here, to be kept while it reads.
/// Without a payer there is no line to wait in.
pub(crate) async fn read_turn() -> Result<Option<Turn<Arc<Turns>>>, Busy> {
    match costs() {
        Some(costs) => turn_at(costs.payer.reads(), Duration::ZERO).await.map(Some),
        None => Ok(None),
    }
}

/// Charges the time since `from` when dropped, so a panic is charged too.
struct Bill {
    work: Work,
    costs: Arc<Costs>,
    from: Instant,
}

impl Drop for Bill {
    fn drop(&mut self) {
        self.costs.pay(self.work, self.from.elapsed());
    }
}

/// `run`, which is `work`, to be run on another thread: the time it takes there is charged to whoever pays for
/// the request being answered here; the time it waits for that thread is not.
pub(crate) fn measured<R>(
    work: Work,
    run: impl FnOnce() -> R + Send + 'static,
) -> impl FnOnce() -> R + Send + 'static {
    let costs = costs();
    move || {
        let _bill = costs.map(|costs| Bill {
            work,
            costs,
            from: Instant::now(),
        });
        run()
    }
}

/// `agree`, which opens a connection, done on the thread that waits for it: `payer` pays for the time it keeps that thread,
/// not for the time it waits, also when it is given up.
pub(crate) async fn polled<F: Future>(payer: Arc<dyn Payer>, agree: F) -> F::Output {
    let costs = Costs::of(payer);
    let mut agree = std::pin::pin!(agree);
    std::future::poll_fn(|cx| {
        let _bill = Bill {
            work: Work::Connections,
            costs: Arc::clone(&costs),
            from: Instant::now(),
        };
        agree.as_mut().poll(cx)
    })
    .await
}

#[cfg(test)]
#[path = "cost_tests.rs"]
pub(crate) mod tests;
