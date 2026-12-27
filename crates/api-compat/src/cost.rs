//! What a request costs this machine, measured and not estimated: the time its reads and its
//! questions to the node keep a thread. Whoever pays for the request (its client's budget, when
//! the API is public) is charged as each piece of work ends, also when the client is gone before
//! the answer. Without a payer, as for this machine's own clients, nothing is measured.

use std::future::Future;
use std::ops::Deref;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::turns::{Client, Turn, Turns, turn};

/// The longest a request waits for turns, all of its waits together; past it the machine has more
/// to do than it can, and the request is refused instead of kept.
/// In tests, longer than a loaded machine makes them wait for one another: they share the turns.
const LONGEST_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 5 });

/// How far ahead of the line's clock a client's may go without its turns starting later: what a
/// page or two cost, so that who asks for one thing after another does not wait at each.
const AHEAD: Duration = Duration::from_millis(5);

/// What a request's work is done with. Each has its own turns, shared out by what
/// each client uses of that same thing: a client that only reads is not behind one that only runs previews.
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
    /// Its clock for `work`, which goes on by what it pays (see [`crate::turns`]).
    fn clock(&self, work: Work) -> Duration;
    /// Puts its clock for `work` at `start`, if it is behind.
    fn begins(&self, work: Work, start: Duration);
    /// The threads its reads take turns at.
    fn reads(&self) -> Arc<Turns>;
}

/// A request's payer, and how long the request has waited for turns.
struct Paying {
    payer: Arc<dyn Payer>,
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

/// Whoever pays for the request answered here.
fn payer() -> Option<Arc<dyn Payer>> {
    PAYING.try_with(|paying| Arc::clone(&paying.payer)).ok()
}

/// `answer`, whose measured work `payer` pays.
pub(crate) async fn paid_by<F: Future>(payer: Arc<dyn Payer>, answer: F) -> F::Output {
    let waited = Mutex::default();
    PAYING.scope(Paying { payer, waited }, answer).await
}

/// `answer`, to be run as a task of its own, paid by whoever pays for the request answered here;
/// what it waits for turns is counted apart.
pub(crate) fn still_paid<F>(answer: F) -> impl Future<Output = F::Output> + Send + 'static
where
    F: Future + Send + 'static,
    F::Output: Send,
{
    let payer = payer();
    async move {
        match payer {
            Some(payer) => paid_by(payer, answer).await,
            None => answer.await,
        }
    }
}

/// The request has waited [`LONGEST_WAIT`] for its turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Busy;

/// A request that asks for a turn. This machine's own clients, without a payer, go before everyone.
struct Asked {
    payer: Option<Arc<dyn Payer>>,
    work: Work,
    expected: Duration,
}

impl Client for Asked {
    fn start(&self, now: Duration) -> Duration {
        self.payer.as_ref().map_or(Duration::ZERO, |payer| {
            now.max(payer.clock(self.work).saturating_sub(AHEAD))
        })
    }

    fn begins(&self, start: Duration) {
        if let Some(payer) = &self.payer {
            payer.begins(self.work, start);
        }
    }

    fn is_new(&self) -> bool {
        let clock = self.payer.as_ref().map(|payer| payer.clock(self.work));
        clock.is_some_and(|clock| clock.is_zero())
    }

    fn expected(&self) -> Duration {
        self.payer
            .as_ref()
            .map_or(Duration::ZERO, |_| self.expected)
    }
}

/// A turn at `turns` for the request answered here, once it is its client's; it is `expected` to
/// take that long.
pub(crate) async fn turn_at<T: Deref<Target = Turns>>(
    turns: T,
    expected: Duration,
) -> Result<Turn<T>, Busy> {
    let waited = PAYING.try_with(|paying| paying.waited(Duration::ZERO));
    let longest = LONGEST_WAIT.saturating_sub(waited.unwrap_or_default());
    let asked = Asked {
        payer: payer(),
        work: turns.work(),
        expected,
    };
    let from = tokio::time::Instant::now();
    // A turn that is free is taken also when there is no time left to wait.
    let turn = tokio::time::timeout(longest, turn(turns, Box::new(asked))).await;
    // Without a payer nothing is counted.
    let _ = PAYING.try_with(|paying| paying.waited(from.elapsed()));
    turn.map_err(|_| Busy)
}

/// The turn at a thread for a read of the request answered here, to be kept while it reads.
/// Without a payer there is no line to wait in.
pub(crate) async fn read_turn() -> Result<Option<Turn<Arc<Turns>>>, Busy> {
    match payer() {
        Some(payer) => turn_at(payer.reads(), Duration::ZERO).await.map(Some),
        None => Ok(None),
    }
}

/// Charges the time since `from` when dropped, so a panic is charged too.
struct Bill {
    work: Work,
    payer: Arc<dyn Payer>,
    from: Instant,
}

impl Drop for Bill {
    fn drop(&mut self) {
        self.payer.pay(self.work, self.from.elapsed());
    }
}

/// `run`, which is `work`, to be run on another thread: the time it takes there is charged to whoever pays for
/// the request being answered here; the time it waits for that thread is not.
pub(crate) fn measured<R>(
    work: Work,
    run: impl FnOnce() -> R + Send + 'static,
) -> impl FnOnce() -> R + Send + 'static {
    let payer = payer();
    move || {
        let _bill = payer.map(|payer| Bill {
            work,
            payer,
            from: Instant::now(),
        });
        run()
    }
}

/// `agree`, which opens a connection, done on the thread that waits for it: `payer` pays for the time it keeps that thread,
/// not for the time it waits, also when it is given up.
pub(crate) async fn polled<F: Future>(payer: Arc<dyn Payer>, agree: F) -> F::Output {
    let mut agree = std::pin::pin!(agree);
    std::future::poll_fn(|cx| {
        let _bill = Bill {
            work: Work::Connections,
            payer: Arc::clone(&payer),
            from: Instant::now(),
        };
        agree.as_mut().poll(cx)
    })
    .await
}

#[cfg(test)]
#[path = "cost_tests.rs"]
pub(crate) mod tests;
