//! `/transaction/status`: whether an intent is committed, which the node keeps by intent, and
//! what became of the transactions submitted here for it.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::response::Response;
use radix_common::crypto::Hash;
use radix_transactions::prelude::{
    NotarizedTransactionHash, TransactionHashBech32Decoder, TransactionHashBech32Encoder,
    TransactionIntentHash,
};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::http::at_state::current_state;
use crate::http::errors::internal;
use crate::http::node::{CoreApi, on_its_own_thread};
use crate::http::parse::parse_body;
use crate::http::reads::{Answer, Reading, ok_page};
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
/// none, `Err` when the answer does not read.
fn committed_in(answer: &(u16, Vec<u8>)) -> Result<Option<Committed>, ()> {
    let (200, body) = answer else {
        return Err(());
    };
    let body: Value = serde_json::from_slice(body).map_err(|_| ())?;
    let failed = match body["intent_status"].as_str().ok_or(())? {
        "CommittedSuccess" => false,
        "CommittedFailure" => true,
        _ => return Ok(None),
    };
    let payloads = body["known_payloads"].as_array().ok_or(())?;
    let payload = payloads
        .iter()
        .find(|p| p["state_version"].is_u64())
        .ok_or(())?;
    let text = |name: &str| payload[name].as_str().map(str::to_owned);
    Ok(Some(Committed {
        version: payload["state_version"].as_u64().ok_or(())?,
        payload: text("payload_hash_bech32m").ok_or(())?,
        failure: failed.then(|| text("error_message").unwrap_or_default()),
    }))
}

async fn committed(api: &ApiState, intent: Hash) -> Result<Option<Committed>, Response> {
    let silent = || internal("the node did not answer about the transaction");
    let node: Arc<dyn CoreApi> = api.node.clone().ok_or_else(silent)?;
    let request = json!({
        "network": api.network.logical_name,
        "intent_hash": hex::encode(intent),
    })
    .to_string();
    let said = on_its_own_thread(&LOOKUPS, move || {
        node.post("/core/transaction/status", request.as_bytes(), WITHIN)
    })
    .await;
    committed_in(&said.flatten().ok_or_else(silent)?).map_err(|()| silent())
}

/// `/transaction/status`.
pub(super) async fn status(
    State(api): State<Arc<ApiState>>,
    Extension(submissions): Extension<Arc<Submissions>>,
    body: Bytes,
) -> Answer {
    let request = parse_body::<shapes::TransactionStatusRequest>(&body, &api.network)?;
    let reader = Arc::clone(&api);
    let state = tokio::task::spawn_blocking(move || {
        let index = Reading::new(&reader);
        check_lag(&index, "Read")?;
        current_state(&index)
    })
    .await
    .map_err(|_| internal("the read stopped"))??;
    let asked = request["intent_hash"].as_str().unwrap_or_default();
    let decoder = TransactionHashBech32Decoder::new(&api.network);
    // Any other address of the network passes the request's rules; no intent has it.
    let intent = decoder.validate_and_decode::<TransactionIntentHash>(asked);
    let (committed, submitted) = match intent {
        Ok(intent) => (
            // The node may be ahead of the index: what it committed later is not yet so here.
            committed(&api, intent.0)
                .await?
                .filter(|c| c.version <= state.state_version),
            submissions.of_intent(&intent.0),
        ),
        Err(_) => (None, Vec::new()),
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
