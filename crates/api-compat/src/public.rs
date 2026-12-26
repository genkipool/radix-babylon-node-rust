//! The API as anyone on the network sees it: every client has a budget of this machine's work,
//! checked before anything of the request is read, and web pages of any site may call it, as they
//! may the Gateway. This machine's own clients use the private address, without budgets.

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

pub use budget::Budget;
use budget::Budgets;

/// The longest a request may take, from its head to its answer: a body sent a byte at a time
/// trips no idle limit.
const ANSWER_TIME: Duration = Duration::from_secs(60);

/// What the public address keeps between requests.
#[derive(Debug)]
pub struct Public {
    budgets: Budgets,
    answer_time: Duration,
}

impl Public {
    /// Gives each client `budget`.
    #[must_use]
    pub fn new(budget: Budget) -> Self {
        Self {
            budgets: Budgets::new(budget),
            answer_time: ANSWER_TIME,
        }
    }

    /// The answer of `app` to a request of `client`: `429` when the client has spent its budget,
    /// `408` when the request takes too long.
    pub async fn answer(&self, client: IpAddr, request: Request, app: Router) -> Response {
        let account = match self.budgets.admit(client, Instant::now()) {
            Ok(account) => account,
            Err(wait) => return cors::open_to_pages(spent(wait)),
        };
        if let Some(answer) = cors::preflight(&request) {
            return answer;
        }
        let answer = crate::cost::paid_by(Arc::new(account), app.oneshot(request));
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
