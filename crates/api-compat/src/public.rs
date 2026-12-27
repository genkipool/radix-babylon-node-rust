//! The API as anyone on the network sees it: every client has a budget of this machine's work,
//! checked before anything of the request is read, and web pages of any site may call it, as they
//! may the Gateway. This machine's own clients use the private address, without budgets.

mod address;
mod budget;
mod cors;
mod sending;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use tower::ServiceExt as _;

pub use address::Proxies;
pub(crate) use address::{Name, network, subscriber};
pub use budget::Budget;
use budget::{Account, Budgets};
use sending::Memory;

use crate::cost::Work;
use crate::turns::Turns;

/// The longest a request may take, from its head to its answer: a body sent a byte at a time
/// trips no idle limit.
const ANSWER_TIME: Duration = Duration::from_secs(60);

/// What the public address keeps between requests.
#[derive(Debug)]
pub struct Public {
    budgets: Option<Budgets>,
    /// What clients spend on opening encrypted connections.
    connections: Option<Budgets>,
    proxies: Proxies,
    sending: Memory,
    answer_time: Duration,
}

impl Public {
    /// Gives each client `budget`, or no limit without one, and the `read_threads` first to whoever
    /// has used them least lately; who the client is, `proxies` say.
    #[must_use]
    pub fn new(budget: Option<Budget>, read_threads: usize, proxies: Proxies) -> Self {
        let reads = Arc::new(Turns::new(read_threads.max(1), Work::Reads));
        let budgets = |budget| Budgets::new(budget, Arc::clone(&reads));
        Self {
            budgets: budget.map(budgets),
            connections: budget.map(|b| budgets(b.of_connections())),
            proxies,
            sending: Memory::default(),
            answer_time: ANSWER_TIME,
        }
    }

    /// What `agree`, which opens an encrypted connection from `peer`, comes to; `None` if that
    /// client has opened too many lately. The proxies believed bring everyone's: no limit.
    pub(crate) async fn opened<F: Future>(&self, peer: IpAddr, agree: F) -> Option<F::Output> {
        let limited = self.connections.as_ref();
        let Some(budgets) = limited.filter(|_| !self.proxies.believes(peer)) else {
            return Some(agree.await);
        };
        let account = budgets.admit(peer, Instant::now()).ok()?;
        Some(crate::cost::polled(Arc::new(account), agree).await)
    }

    /// The answer of `app` to a request that came from `peer`: `429` when its client has spent
    /// its budget, `408` when the request takes too long, `503` when too many answers are still
    /// being sent.
    pub async fn answer(&self, peer: IpAddr, request: Request, app: Router) -> Response {
        let client = self.proxies.client(peer, request.headers());
        let admitted = (self.budgets.as_ref()).map(|b| b.admit(client, Instant::now()));
        let account = match admitted.transpose() {
            Ok(account) => account,
            Err(wait) => return cors::open_to_pages(spent(wait)),
        };
        if let Some(answer) = cors::preflight(&request) {
            return answer;
        }
        let answer = self.in_turn(account, request, app);
        let answer = match tokio::time::timeout(self.answer_time, answer).await {
            Ok(answer) => answer,
            Err(_) => turned_away(StatusCode::REQUEST_TIMEOUT, "The request took too long"),
        };
        cors::open_to_pages(answer)
    }

    /// The answer of `app` once the client of `account` has a turn, which it keeps until the
    /// answer is sent.
    async fn in_turn(&self, account: Option<Account>, request: Request, app: Router) -> Response {
        let account = match account {
            Some(account) => match account.in_turn().await {
                Ok(account) => Some(Arc::new(account)),
                Err(wait) => return spent(wait),
            },
            None => None,
        };
        let answer = app.oneshot(request);
        let answer = match account.clone() {
            Some(payer) => crate::cost::paid_by(payer, answer).await,
            None => answer.await,
        };
        let Ok(answer) = answer;
        let sent = self.sending.send(answer, account);
        sent.unwrap_or_else(|| {
            let message = "This node is sending too many answers now";
            come_back(StatusCode::SERVICE_UNAVAILABLE, message, 1)
        })
    }
}

/// The answer to a client that has spent its budget: when to come back, in whole seconds.
fn spent(wait: Duration) -> Response {
    let message = "This client has used up its share of this node for now";
    let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    come_back(StatusCode::TOO_MANY_REQUESTS, message, seconds.max(1))
}

/// The answer to a request that has waited too long for its turn.
pub(crate) fn busy() -> Response {
    let message = "This node has more requests than it can answer now";
    come_back(StatusCode::SERVICE_UNAVAILABLE, message, 1)
}

/// A refusal that ends in `seconds`.
fn come_back(status: StatusCode, message: &str, seconds: u64) -> Response {
    let mut answer = turned_away(status, message);
    let seconds = HeaderValue::from(seconds);
    answer.headers_mut().insert(header::RETRY_AFTER, seconds);
    answer
}

/// A refusal in the shape of the Gateway's errors.
fn turned_away(status: StatusCode, message: &str) -> Response {
    let body = serde_json::json!({
        "message": message,
        "code": status.as_u16(),
        "trace_id": crate::http::errors::trace_id(),
    });
    (status, axum::Json(body)).into_response()
}

#[cfg(test)]
#[path = "public_tests.rs"]
mod tests;
