//! `/state/validators/list`'s handler: its request checked as the Gateway's
//! `StateValidatorsListRequestValidator` checks it, then read with [`crate::validators`].

use std::sync::{Arc, Mutex, PoisonError};

use axum::Extension;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderValue;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse as _, Response};
use serde::Serialize;
use tokio::sync::watch;

use super::at_state::{not_readable, pinned};
use crate::http::ApiState;
use crate::http::errors::{failed, internal, unread};
use crate::http::parse::{parse_body, parse_paging};
use crate::http::reads::{Answer, Reading, blocking, read};
use crate::model::LedgerState;
use crate::shapes;
use crate::validators::{ListError, PAGE_SIZE, ValidatorsPage, validators_page};

/// The whole list at the newest version asked for, as it was answered, or while it is being read.
/// It is the longest answer most pages ask for, the same to everyone until the ledger moves, so
/// it is read once, on a task of its own: no client pays for what all are told, and whoever waits
/// for it keeps no thread.
#[derive(Debug, Default)]
pub(super) struct Newest(Mutex<Option<(u64, Coming)>>);

/// An answer that is there, or will be; closed without one when its read failed.
type Coming = watch::Receiver<Option<Bytes>>;

impl Newest {
    /// The answer at `version` or a later one: the one kept, or what `read` gives. `None` when it
    /// could not be read; whoever asks next reads it again.
    async fn at<F>(&self, version: u64, read: impl FnOnce() -> F + Send) -> Option<Bytes>
    where
        F: Future<Output = Result<Bytes, Response>> + Send + 'static,
    {
        let mut coming = {
            let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let good = |coming: &Coming| coming.has_changed().is_ok() || coming.borrow().is_some();
            let found = (kept.as_ref()).filter(|(of, coming)| *of >= version && good(coming));
            if let Some((_, coming)) = found {
                coming.clone()
            } else {
                let (told, coming) = watch::channel(None);
                let read = read();
                tokio::spawn(async move {
                    if let Ok(answer) = read.await {
                        told.send_replace(Some(answer));
                    }
                });
                *kept = Some((version, coming.clone()));
                coming
            }
        };
        let answer = coming.wait_for(Option::is_some).await.ok()?;
        answer.clone()
    }
}

/// The body of the answer at `state`: the page from `cursor` on.
fn list_body(
    api: &Reading<'_>,
    ledger_state: LedgerState,
    cursor: Option<&str>,
) -> Result<Bytes, Response> {
    #[derive(Serialize)]
    struct Body {
        ledger_state: LedgerState,
        validators: ValidatorsPage,
    }
    let at = (ledger_state.state_version, ledger_state.epoch);
    let page = (cursor, PAGE_SIZE);
    let validators =
        validators_page(&api.store, &api.encoder(), at, page).map_err(|e| match e {
            ListError::Unread(e) => unread(e),
            ListError::NoActiveSet => {
                internal("this index was made without the active validator set")
            }
            ListError::NoHistory => not_readable(at.0),
        })?;
    let body = Body {
        ledger_state,
        validators,
    };
    let body = serde_json::to_vec(&body).map_err(|e| failed("an answer does not write", e))?;
    Ok(body.into())
}

/// Every validator, in the order they were created.
pub(super) async fn validators_list(
    State(api): State<Arc<ApiState>>,
    Extension(newest): Extension<Arc<Newest>>,
    body: Bytes,
) -> Answer {
    let value = parse_body::<shapes::StateValidatorsListRequest>(&body, &api.network)?;
    let (cursor, at_version) = parse_paging(&value)?;
    if cursor.is_none() && at_version.is_none() {
        let version = read(&api, |index| {
            Ok(pinned(index, None, &[])?.state.state_version)
        });
        let version = version.await?;
        // Its view is taken as it is read: of `version` or later.
        let of = Arc::clone(&api);
        let whole = || async move {
            read(&of, |index| {
                let state = pinned(index, None, &[])?.state;
                list_body(index, state, None)
            })
            .await
        };
        if let Some(body) = newest.at(version, whole).await {
            return Ok(json(body));
        }
        // Its own read says why it cannot be.
    }
    blocking(api, move |api| -> Answer {
        let ledger_state = pinned(api, at_version, &[])?.state;
        Ok(json(list_body(api, ledger_state, cursor.as_deref())?))
    })
    .await
}

fn json(body: Bytes) -> Response {
    let json = HeaderValue::from_static("application/json");
    ([(CONTENT_TYPE, json)], body).into_response()
}

#[cfg(test)]
#[path = "validators_newest_tests.rs"]
mod tests;
