//! The API as anyone on the network sees it: every client has a budget of this machine's work,
//! checked before anything of the request is read, and web pages of any site may call it, as they
//! may the Gateway. This machine's own clients use the private address, without budgets.

mod address;
mod budget;
mod cors;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use tower::ServiceExt as _;

pub use address::Proxies;
pub(crate) use address::subscriber;
pub use budget::Budget;
use budget::Budgets;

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
    answer_time: Duration,
}

impl Public {
    /// Gives each client `budget`, or no limit without one; who the client is, `proxies` say.
    #[must_use]
    pub fn new(budget: Option<Budget>, proxies: Proxies) -> Self {
        Self {
            budgets: budget.map(Budgets::new),
            connections: budget.map(|b| Budgets::new(b.of_connections())),
            proxies,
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
    /// its budget, `408` when the request takes too long.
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
        let answer = async {
            match account {
                Some(account) => match account.in_turn().await {
                    Ok(account) => {
                        crate::cost::paid_by(Arc::new(account), app.oneshot(request)).await
                    }
                    Err(wait) => Ok(spent(wait)),
                },
                None => app.oneshot(request).await,
            }
        };
        let answer = match tokio::time::timeout(self.answer_time, answer).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(never)) => match never {},
            Err(_) => turned_away(StatusCode::REQUEST_TIMEOUT, "The request took too long"),
        };
        cors::open_to_pages(answer)
    }
}

/// The answer to a client that has spent its budget: when to come back, in whole seconds.
fn spent(wait: Duration) -> Response {
    let mut answer = turned_away(
        StatusCode::TOO_MANY_REQUESTS,
        "This client has used up its share of this node for now",
    );
    let seconds = wait.as_millis().div_ceil(1000).max(1);
    if let Ok(seconds) = HeaderValue::from_str(&seconds.to_string()) {
        answer.headers_mut().insert(header::RETRY_AFTER, seconds);
    }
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
