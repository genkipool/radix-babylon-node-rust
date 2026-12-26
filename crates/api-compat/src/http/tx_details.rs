//! `/transaction/committed-details`: where an intent is committed and what its transaction did,
//! both asked of the node, with what the index knows of the entities it touched.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use radixd_index_store::Rows as _;
use radixd_indexer::round_at;
use serde::Serialize;
use serde_json::Value;

use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::errors::{failed, transaction_not_found, unread};
use crate::http::node_rounds::NodeRounds;
use crate::http::node_stream::{no_round, not_told, stream};
use crate::http::parse::{decode_intent, parse_at_version, parse_body};
use crate::http::reads::{Answer, ok_page, read};
use crate::http::tx_status::committed;
use crate::model::LedgerState;
use crate::shapes;
use crate::tx_details::{Context, OptIns, take};

/// `/transaction/committed-details`.
pub(super) async fn committed_details(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::TransactionCommittedDetailsRequest>(&body, &api.network)?;
    let opt_ins = OptIns::of(&request);
    let at = parse_at_version(&request)?;
    let ledger_state = read(&api, move |index| Ok(pinned(index, at, &[])?.state)).await?;

    let asked = request["intent_hash"].as_str().unwrap_or_default();
    let not_found = || transaction_not_found(asked);
    let intent = decode_intent(asked, &api.network).ok_or_else(not_found)?;
    let version = committed(&api, intent)
        .await?
        .map(|committed| committed.version)
        // The node may be ahead of the index, or the answer asked for at an earlier version.
        .filter(|&version| version <= ledger_state.state_version)
        .ok_or_else(not_found)?;

    let request = opt_ins.node_request(&api.network.logical_name, version, 1);
    let mut answer = stream(&api, request).await.map_err(not_told)?;
    let transaction = take(&mut answer, "/transactions/0");
    let round = read(&api, move |index| {
        round_at(&index.store, version).map_err(unread)
    })
    .await?;
    let round = match round {
        Some((_, round)) => round,
        None => NodeRounds::new(&api)
            .of(version, &transaction)
            .await
            .map_err(not_told)?
            .ok_or_else(no_round)?,
    };

    #[derive(Serialize)]
    struct Body {
        ledger_state: LedgerState,
        transaction: Value,
    }
    let transaction = read(&api, move |index| {
        let top = index.store.cursor().map_err(unread)?.unwrap_or(version);
        Context::new(&index.store, index.network, top)
            .committed_info(transaction, round, opt_ins)
            .map_err(|e| failed("the transaction does not read", e))
    })
    .await?;
    ok_page(Body {
        ledger_state,
        transaction,
    })
}
