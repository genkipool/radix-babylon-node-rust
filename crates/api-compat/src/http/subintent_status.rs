//! `/transaction/subintent-status`: whether a subintent has been committed as a success, which
//! the index keeps by its hash.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use radix_common::crypto::Hash;
use radix_transactions::prelude::{TransactionHashBech32Encoder, TransactionIntentHash};
use radixd_index_store::{Rows, Table, decode_subintent};
use serde::Serialize;

use crate::http::at_state::current_state;
use crate::http::errors::{internal, unread};
use crate::http::parse::{asked_subintent, parse_body};
use crate::http::reads::{Answer, Reading, blocking, ok_page};
use crate::http::{ApiState, check_lag};
use crate::model::LedgerState;
use crate::shapes;

const COMMITTED: &str = "The subintent has been successfully committed to the ledger at the given \
    finalized_state_version. Use the committed details endpoint to read further details.";
const UNKNOWN: &str = "The gateway has not seen the subintent committed as a success, but \
    otherwise, its status is unknown. It may not exist, it may have expired, it may still be \
    possible for it to commit as a success. Note that, unlike transaction intents, subintents \
    can commit as a failure 0 or more times and still commit as a success.";

#[derive(Serialize)]
struct Body {
    ledger_state: LedgerState,
    subintent_status: &'static str,
    subintent_status_description: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    finalized_at_state_version: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    finalized_at_transaction_intent_hash: Option<String>,
}

/// `/transaction/subintent-status`.
pub(super) async fn subintent_status(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::TransactionSubintentStatusRequest>(&body, &api.network)?;
    let asked = request["subintent_hash"].as_str().unwrap_or_default();
    let subintent = asked_subintent(asked, &api.network);
    blocking(api, move |index| status_of(index, subintent)).await
}

fn status_of(index: &Reading<'_>, subintent: Option<Hash>) -> Answer {
    check_lag(index, "Read")?;
    let ledger_state = current_state(index)?;
    let row = match subintent {
        Some(hash) => index
            .store
            .lookup(Table::Subintent, hash.as_ref())
            .map_err(unread)?,
        None => None,
    };
    let Some(row) = row else {
        return ok_page(Body {
            ledger_state,
            subintent_status: "Unknown",
            subintent_status_description: UNKNOWN,
            finalized_at_state_version: None,
            finalized_at_transaction_intent_hash: None,
        });
    };
    let (version, intent) =
        decode_subintent(&row).ok_or_else(|| internal("a subintent's row does not read"))?;
    let intent = TransactionHashBech32Encoder::new(index.network)
        .encode(&TransactionIntentHash(Hash(intent)))
        .map_err(|_| internal("an intent hash does not encode"))?;
    ok_page(Body {
        ledger_state,
        subintent_status: "CommittedSuccess",
        subintent_status_description: COMMITTED,
        finalized_at_state_version: Some(version),
        finalized_at_transaction_intent_hash: Some(intent),
    })
}
