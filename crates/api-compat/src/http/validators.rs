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

use super::at_state::{not_readable, pinned};
use crate::http::ApiState;
use crate::http::errors::{failed, internal, unread};
use crate::http::parse::{parse_body, parse_paging};
use crate::http::reads::{Answer, Reading, blocking};
use crate::model::LedgerState;
use crate::shapes;
use crate::validators::{ListError, PAGE_SIZE, ValidatorsPage, validators_page};

/// The whole list at the newest version asked for, as it was answered. It is the longest answer
/// most pages ask for, the same to everyone until the ledger moves, so it is read once.
#[derive(Debug, Default)]
pub(super) struct Newest(Mutex<Option<(u64, Bytes)>>);

impl Newest {
    /// The answer at `version`: the one kept, or what `read` gives, which is kept if it is newer.
    /// Whoever asks while it is being read waits for it.
    fn at(
        &self,
        version: u64,
        read: impl FnOnce() -> Result<Bytes, Response>,
    ) -> Result<Bytes, Response> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, answer)) = kept.as_ref().filter(|(of, _)| *of == version) {
            return Ok(answer.clone());
        }
        let answer = read()?;
        if kept.as_ref().is_none_or(|(of, _)| *of < version) {
            *kept = Some((version, answer.clone()));
        }
        Ok(answer)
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
    blocking(api, move |api| -> Answer {
        let whole = cursor.is_none() && at_version.is_none();
        let ledger_state = pinned(api, at_version, &[])?.state;
        let version = ledger_state.state_version;
        let read = || list_body(api, ledger_state, cursor.as_deref());
        let body = if whole {
            newest.at(version, read)?
        } else {
            read()?
        };
        let json = HeaderValue::from_static("application/json");
        Ok(([(CONTENT_TYPE, json)], body).into_response())
    })
    .await
}

#[cfg(test)]
#[test]
fn the_list_is_read_once_for_each_version_and_a_failure_is_not_kept() {
    let newest = Newest::default();
    let at = |version, text: &'static str| {
        let answer = newest.at(version, || Ok(Bytes::from_static(text.as_bytes())));
        answer.unwrap_or_else(|_| unreachable!())
    };
    assert!(newest.at(7, || Err(internal("no"))).is_err());
    assert_eq!(at(7, "seven"), "seven");
    assert_eq!(at(7, "not read"), "seven");
    // Of a view taken before: answered, and not kept.
    assert_eq!(at(6, "six"), "six");
    assert_eq!(at(7, "not read"), "seven");
    assert_eq!(at(8, "eight"), "eight");
    assert_eq!(at(8, "not read"), "eight");
}
