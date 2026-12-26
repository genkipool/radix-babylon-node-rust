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
use tokio::sync::Semaphore;

use crate::http::at_state::current_state;
use crate::http::errors::failed;
use crate::http::node::{CoreApi, NO_NODE, on_its_own_thread, refused};
use crate::http::parse::{decode_intent, parse_body};
use crate::http::reads::{Answer, ok_page};
use crate::http::tx_details::read;
use crate::http::{ApiState, check_lag};
use crate::shapes;
use crate::submissions::Submissions;
use crate::tx_status::{Committed, status_answer};

/// The longest answer waited for: the node looks up two keys.
const WITHIN: Duration = Duration::from_secs(5);

/// How many intents the node is asked about at once for this API; more wait, holding no thread.
const AT_ONCE: usize = 16;
static LOOKUPS: Semaphore = Semaphore::const_new(AT_ONCE);

/// What the Core API's `/core/transaction/status` says of a commit: `Ok(None)` when there is
/// none, `Err` with the reason when the answer is of no use.
fn committed_in(status: u16, body: &[u8]) -> Result<Option<Committed>, String> {
    if status != 200 {
        return Err(refused(status, body));
    }
    let unread = |why: &str| format!("its answer does not read: {why}");
    let body: Value = serde_json::from_slice(body).map_err(|e| unread(&e.to_string()))?;
    let intent_status = body["intent_status"].as_str();
    let failed = match intent_status.ok_or_else(|| unread("no intent status"))? {
        "CommittedSuccess" => false,
        "CommittedFailure" => true,
        _ => return Ok(None),
    };
    let mut payloads = body["known_payloads"].as_array().into_iter().flatten();
    let (payload, version) = payloads
        .find_map(|p| Some((p, p["state_version"].as_u64()?)))
        .ok_or_else(|| unread("no committed payload"))?;
    let text = |name: &str| payload[name].as_str().map(str::to_owned);
    Ok(Some(Committed {
        version,
        payload: text("payload_hash_bech32m").ok_or_else(|| unread("no payload hash"))?,
        failure: failed.then(|| text("error_message").unwrap_or_default()),
    }))
}

/// Where the node has `intent` committed, and as what.
pub(super) async fn committed(api: &ApiState, intent: Hash) -> Result<Option<Committed>, Response> {
    let untold = |why: String| failed("the node did not tell the transaction's status", why);
    let node: Arc<dyn CoreApi> = (api.node.clone()).ok_or_else(|| untold(NO_NODE.into()))?;
    let request = json!({
        "network": api.network.logical_name,
        "intent_hash": hex::encode(intent),
    })
    .to_string();
    let said = on_its_own_thread(&LOOKUPS, move || {
        node.post("/core/transaction/status", request.as_bytes(), WITHIN)
    })
    .await;
    said.flatten()
        .and_then(|(status, body)| committed_in(status, &body))
        .map_err(untold)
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
