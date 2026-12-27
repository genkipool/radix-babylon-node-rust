//! The node, for the routes only it can answer.

use std::time::Duration;

use axum::response::Response;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::cost::{Busy, measured, turn_at};
use crate::http::ApiState;
use crate::http::errors::failed;
use crate::turns::Turns;

/// What the node answered: its status and body, or why there is no answer, in the system's words.
pub type NodeAnswer = Result<(u16, Vec<u8>), String>;

/// Why nothing was asked in a process that has no node.
pub(super) const NO_NODE: &str = "there is no node to ask";

/// Why the node was not asked, or what it said was not told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NotAsked {
    /// Too many ask it now.
    Busy,
    /// Something is wrong: what, for the operator.
    Failed(String),
}

impl From<Busy> for NotAsked {
    fn from(Busy: Busy) -> Self {
        Self::Busy
    }
}

impl From<String> for NotAsked {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl NotAsked {
    /// The answer to a client who was to be told `what`.
    pub(super) fn answer(self, what: &'static str) -> Response {
        match self {
            Self::Busy => crate::public::busy(),
            Self::Failed(why) => failed(what, why),
        }
    }
}

/// This machine's node, asked over its Core API.
pub trait CoreApi: std::fmt::Debug + Send + Sync {
    /// What the node answers a POST of `body` to `path` with.
    ///
    /// # Errors
    /// Why there is no whole answer `within` that time: the operator is told it.
    fn post(&self, path: &str, body: &[u8], within: Duration) -> NodeAnswer;
}

/// What the node says is wrong, in an answer that is a refusal.
pub(super) fn message_in(refusal: &[u8]) -> Option<String> {
    let mut refusal: Value = serde_json::from_slice(refusal).ok()?;
    match refusal.get_mut("message")?.take() {
        Value::String(message) => Some(message),
        _ => None,
    }
}

/// Why an answer with `status` is of no use, for the operator.
pub(super) fn refused(status: u16, body: &[u8]) -> String {
    match message_in(body) {
        Some(why) => format!("it answered with status {status}: {why}"),
        None => format!("it answered with status {status}"),
    }
}

/// Why an answer that is not what this API knows how to read is of no use, for the operator.
pub(super) fn does_not_read(why: impl std::fmt::Display) -> String {
    format!("its answer does not read: {why}")
}

/// Asks the node, on a thread of its own ([`on_its_own_thread`]), for `path` with `request`; what
/// it answers goes through `form` on that thread too.
///
/// # Errors
/// Why nothing was asked, too long a wait for a turn among them, or `form` did not end.
pub(super) async fn asked<R: Send + 'static>(
    api: &ApiState,
    turns: &'static Turns,
    (path, request): (&'static str, Value),
    within: Duration,
    form: impl FnOnce(NodeAnswer) -> R + Send + 'static,
) -> Result<R, NotAsked> {
    let node = (api.node.clone()).ok_or_else(|| NO_NODE.to_owned())?;
    let request = request.to_string();
    let expected = turns.work().expected(request.len());
    on_its_own_thread((turns, expected), move || {
        form(node.post(path, request.as_bytes(), within))
    })
    .await
}

/// Runs `work`, which waits for the node, on a thread of its own: the runtime's blocking threads
/// are few (`[index] api_read_threads`), and a node that does not answer would keep them from
/// the index's reads. It has one of the `turns`, which go first to whoever has paid least lately
/// and is `expected` to take least, until it ends, also when the client is gone before.
///
/// # Errors
/// The wait for a turn was too long, or why `work` did not end.
pub(super) async fn on_its_own_thread<R: Send + 'static>(
    (turns, expected): (&'static Turns, Duration),
    work: impl FnOnce() -> R + Send + 'static,
) -> Result<R, NotAsked> {
    let work = measured(turns.work(), work);
    let turn = turn_at(turns, expected).await?;
    let (done, end) = oneshot::channel();
    std::thread::Builder::new()
        .name("api-node".into())
        .spawn(move || {
            // Nobody waits when the client is gone.
            let _ = done.send(work());
            drop(turn);
        })
        .map_err(|e| format!("no thread to ask it from: {e}"))?;
    end.await
        .map_err(|_| "the thread that asked it stopped".to_owned().into())
}

#[cfg(test)]
#[path = "node_tests.rs"]
mod tests;
