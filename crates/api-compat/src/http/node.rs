//! The node, for the routes only it can answer.

use std::time::Duration;

use tokio::sync::{Semaphore, oneshot};

/// This machine's node, asked over its Core API.
pub trait CoreApi: std::fmt::Debug + Send + Sync {
    /// The status and body the node answers a POST of `body` to `path` with; `None` when it does
    /// not answer `within` that time.
    fn post(&self, path: &str, body: &[u8], within: Duration) -> Option<(u16, Vec<u8>)>;
}

/// Runs `work`, which waits for the node, on a thread of its own: the runtime's blocking threads
/// are few (`[index] api_read_threads`), and a node that does not answer would keep them from
/// the index's reads. It has one of the `turns` until it ends, also when the client is gone
/// before. `None` when it did not end.
pub(super) async fn on_its_own_thread<R: Send + 'static>(
    turns: &'static Semaphore,
    work: impl FnOnce() -> R + Send + 'static,
) -> Option<R> {
    let work = crate::cost::measured(work);
    let turn = turns.acquire().await.ok()?;
    let (done, end) = oneshot::channel();
    std::thread::Builder::new()
        .name("api-node".into())
        .spawn(move || {
            // Nobody waits when the client is gone.
            let _ = done.send(work());
            drop(turn);
        })
        .ok()?;
    end.await.ok()
}
