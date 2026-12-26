//! What a request costs this machine, measured and not estimated: the time its reads and its
//! questions to the node keep a thread. Whoever pays for the request (its client's budget, when
//! the API is public) is charged as each piece of work ends, also when the client is gone before
//! the answer. Without a payer, as for this machine's own clients, nothing is measured.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Who a request's work is charged to.
pub(crate) trait Payer: Send + Sync {
    fn pay(&self, spent: Duration);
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

#[cfg(test)]
#[path = "cost_tests.rs"]
mod tests;
