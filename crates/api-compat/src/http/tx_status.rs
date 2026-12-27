//! `/transaction/status`: whether an intent is committed, which the node keeps by intent, and
//! what became of the transactions submitted here for it.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::response::Response;
use radix_common::crypto::Hash;
use radix_transactions::prelude::{NotarizedTransactionHash, TransactionHashBech32Encoder};
use serde_json::{Value, json};

use crate::cost::Work;
use crate::http::at_state::current_state;
use crate::http::node::{NotAsked, asked, does_not_read, refused};
use crate::http::parse::{decode_intent, parse_body};
use crate::http::reads::{Answer, ok_page, read};
use crate::http::{ApiState, check_lag};
use crate::shapes;
use crate::submissions::Submissions;
use crate::turns::Turns;
use crate::tx_status::{Committed, status_answer};

/// The longest answer waited for: the node looks up two keys.
const WITHIN: Duration = Duration::from_secs(5);

/// How many intents the node is asked about at once for this API; more wait, holding no thread.
const AT_ONCE: usize = 16;
static LOOKUPS: Turns = Turns::new(AT_ONCE, Work::Lookups);

/// What the Core API's `/core/transaction/status` says of a commit: `Ok(None)` when there is
/// none, `Err` with the reason when the answer is of no use.
fn committed_in(status: u16, body: &[u8]) -> Result<Option<Committed>, String> {
    if status != 200 {
        return Err(refused(status, body));
    }
    let body: Value = serde_json::from_slice(body).map_err(does_not_read)?;
    let intent_status = body["intent_status"].as_str();
    let failed = match intent_status.ok_or_else(|| does_not_read("no intent status"))? {
        "CommittedSuccess" => false,
        "CommittedFailure" => true,
        _ => return Ok(None),
    };
    let mut payloads = body["known_payloads"].as_array().into_iter().flatten();
    let (payload, version) = payloads
        .find_map(|p| Some((p, p["state_version"].as_u64()?)))
        .ok_or_else(|| does_not_read("no committed payload"))?;
    let text = |name: &str| payload[name].as_str().map(str::to_owned);
    Ok(Some(Committed {
        version,
        payload: text("payload_hash_bech32m").ok_or_else(|| does_not_read("no payload hash"))?,
        failure: failed.then(|| text("error_message").unwrap_or_default()),
    }))
}

/// Where the node has `intent` committed, and as what.
pub(super) async fn committed(api: &ApiState, intent: Hash) -> Result<Option<Committed>, Response> {
    let request = json!({
        "network": api.network.logical_name,
        "intent_hash": hex::encode(intent),
    });
    let request = ("/core/transaction/status", request);
    let said = asked(api, &LOOKUPS, request, WITHIN, |answer| {
        answer.and_then(|(status, body)| committed_in(status, &body))
    })
    .await;
    said.and_then(|said| said.map_err(NotAsked::Failed))
        .map_err(|why| why.answer("the node did not tell the transaction's status"))
}

/// `/transaction/status`.
pub(super) async fn status(
    State(api): State<Arc<ApiState>>,
    Extension(submissions): Extension<Arc<Submissions>>,
    body: Bytes,
) -> Answer {
    let request = parse_body::<shapes::TransactionStatusRequest>(&body, &api.network)?;
    let state = read(&api, |index| {
        check_lag(index, "Read")?;
        current_state(index)
    })
    .await?;
    let asked = request["intent_hash"].as_str().unwrap_or_default();
    let (committed, submitted) = match decode_intent(asked, &api.network) {
        Some(intent) => (
            // The node may be ahead of the index: what it committed later is not yet so here.
            committed(&api, intent)
                .await?
                .filter(|c| c.version <= state.state_version),
            submissions.of_intent(&intent),
        ),
        None => (None, Vec::new()),
    };
    let encoder = TransactionHashBech32Encoder::new(&api.network);
    ok_page(status_answer(
        &state,
        committed.as_ref(),
        &submitted,
        |hash| {
            // Writing 32 bytes in Bech32m does not fail.
            encoder
                .encode(&NotarizedTransactionHash(*hash))
                .unwrap_or_default()
        },
    ))
}

#[cfg(test)]
#[path = "tx_status_tests.rs"]
mod tests;
