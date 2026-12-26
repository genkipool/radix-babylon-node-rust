//! `/state/validators/list`'s handler: its request checked as the Gateway's
//! `StateValidatorsListRequestValidator` checks it, then read with [`crate::validators`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use serde::Serialize;

use super::at_state::{not_readable, pinned};
use crate::http::ApiState;
use crate::http::errors::{internal, unread};
use crate::http::parse::{parse_body, parse_paging};
use crate::http::reads::{Answer, blocking, ok_page};
use crate::model::LedgerState;
use crate::shapes;
use crate::validators::{ListError, PAGE_SIZE, ValidatorsPage, validators_page};

/// Every validator, in the order they were created.
pub(super) async fn validators_list(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateValidatorsListRequest>(&body, &api.network)?;
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(api, move |api| -> Answer {
        #[derive(Serialize)]
        struct Body {
            ledger_state: LedgerState,
            validators: ValidatorsPage,
        }
        let ledger_state = pinned(api, at_version, &[])?.state;
        let at = (ledger_state.state_version, ledger_state.epoch);
        let page = (cursor.as_deref(), PAGE_SIZE);
        let validators =
            validators_page(&api.store, &api.encoder(), at, page).map_err(|e| match e {
                ListError::Unread(e) => unread(e),
                ListError::NoActiveSet => {
                    internal("this index was made without the active validator set")
                }
                ListError::NoHistory => not_readable(at.0),
            })?;
        ok_page(Body {
            ledger_state,
            validators,
        })
    })
    .await
}
