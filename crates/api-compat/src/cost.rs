//! What a request costs this machine, measured and not estimated: the time its reads and its
//! questions to the node keep a thread. Whoever pays for the request (its client's budget, when
//! the API is public) is charged as each piece of work ends, also when the client is gone before
//! the answer. Without a payer, as for this machine's own clients, nothing is measured.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::turns::{Turn, Turns, turn};

/// The longest a read waits for a thread; past it the machine has more to do than it can, and
/// the request is refused instead of kept.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// Who a request's work is charged to.
pub(crate) trait Payer: Send + Sync {
    fn pay(&self, spent: Duration);
    /// What it has paid lately: who has paid less goes first.
    fn lately(&self) -> Duration;
    /// The threads its reads take turns at.
    fn reads(&self) -> Arc<Turns>;
}

tokio::task_local! {
    static PAYER: Arc<dyn Payer>;
}

/// `answer`, whose measured work `payer` pays.
pub(crate) async fn paid_by<F: Future>(payer: Arc<dyn Payer>, answer: F) -> F::Output {
    PAYER.scope(payer, answer).await
}

/// `answer`, to be run as a task of its own, paid by whoever pays for the request answered here.
pub(crate) fn still_paid<F>(answer: F) -> impl Future<Output = F::Output> + Send + 'static
where
    F: Future + Send + 'static,
    F::Output: Send,
{
    let payer = PAYER.try_with(Arc::clone).ok();
    async move {
        match payer {
            Some(payer) => paid_by(payer, answer).await,
            None => answer.await,
        }
    }
}

/// What whoever pays for the request answered here has paid lately; nothing without a payer, so
/// this machine's own clients go before everyone.
pub(crate) fn lately() -> Duration {
    PAYER.try_with(|payer| payer.lately()).unwrap_or_default()
}

/// The request has waited [`LONGEST_WAIT`] for a thread.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Busy;

/// The turn at a thread for a read of the request answered here, to be kept while it reads.
/// Without a payer there is no line to wait in.
pub(crate) async fn read_turn() -> Result<Option<Turn<Arc<Turns>>>, Busy> {
    let Ok((turns, lately)) = PAYER.try_with(|payer| (payer.reads(), payer.lately())) else {
        return Ok(None);
    };
    let turn = tokio::time::timeout(LONGEST_WAIT, turn(turns, lately));
    turn.await.map(Some).map_err(|_| Busy)
}

/// Charges the time since `from` when dropped, so a panic is charged too.
struct Bill {
    payer: Arc<dyn Payer>,
    from: Instant,
}

impl Drop for Bill {
    fn drop(&mut self) {
        self.payer.pay(self.from.elapsed());
    }
}

/// `work`, to be run on another thread: the time it takes there is charged to whoever pays for
/// the request being answered here; the time it waits for that thread is not.
pub(crate) fn measured<R>(
    work: impl FnOnce() -> R + Send + 'static,
) -> impl FnOnce() -> R + Send + 'static {
    let payer = PAYER.try_with(Arc::clone).ok();
    move || {
        let _bill = payer.map(|payer| Bill {
            payer,
            from: Instant::now(),
        });
        work()
    }
}

/// `work`, done on the thread that waits for it: `payer` pays for the time it keeps that thread,
/// not for the time it waits, also when it is given up.
pub(crate) async fn polled<F: Future>(payer: Arc<dyn Payer>, work: F) -> F::Output {
    let mut work = std::pin::pin!(work);
    std::future::poll_fn(|cx| {
        let _bill = Bill {
            payer: Arc::clone(&payer),
            from: Instant::now(),
        };
        work.as_mut().poll(cx)
    })
    .await
}

#[cfg(test)]
#[path = "cost_tests.rs"]
pub(crate) mod tests;
