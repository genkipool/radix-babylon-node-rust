//! `/transaction/committed-details`: where an intent is committed and what its transaction did,
//! both asked of the node, with what the index knows of the entities it touched.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radixd_index_store::Rows as _;
use radixd_indexer::round_at;
use radixd_ledger_types::RoundInfo;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::errors::{internal, transaction_not_found, unread};
use crate::http::node::on_its_own_thread;
use crate::http::parse::{decode_intent, parse_at_version, parse_body};
use crate::http::reads::{Answer, Reading, ok_page};
use crate::http::tx_status::committed;
use crate::model::LedgerState;
use crate::shapes;
use crate::tx_details::{Context, OptIns, last_round_in, take};

/// The longest answer waited for: the largest transactions take the node a second or two.
const WITHIN: Duration = Duration::from_secs(10);

/// How many transactions the node is asked for at once for this API; more wait, holding no
/// thread.
const AT_ONCE: usize = 8;
static TRANSACTIONS: Semaphore = Semaphore::const_new(AT_ONCE);

/// How many transactions before one are looked through for the round it is in, in turns: a
/// round has a few, and the first look nearly always finds it.
const LOOK_BACK: [u64; 4] = [8, 64, 512, 1000];

/// Why the node's stream gave no transactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Untold {
    /// It has pruned some of what was asked for: the first version it still has.
    Pruned(u64),
    Silent,
}

/// The answer to a client whose transactions the node did not give.
pub(super) fn not_told(_: Untold) -> Response {
    internal("the node did not give the transaction")
}

/// The first version a node that has pruned still has, as its `410 Gone` tells it: the only
/// number of its message.
fn first_kept(refusal: &[u8]) -> Option<u64> {
    let refusal: Value = serde_json::from_slice(refusal).ok()?;
    let message = refusal["message"].as_str()?;
    message.split(' ').find_map(|word| word.parse().ok())
}

/// What the node's stream answers `request` with.
pub(super) async fn stream(api: &ApiState, request: Value) -> Result<Value, Untold> {
    let node = api.node.clone().ok_or(Untold::Silent)?;
    let request = request.to_string();
    let said = on_its_own_thread(&TRANSACTIONS, move || {
        match node.post("/core/stream/transactions", request.as_bytes(), WITHIN)? {
            (200, body) => serde_json::from_slice(&body).ok().map(Ok),
            (410, body) => first_kept(&body).map(|first| Err(Untold::Pruned(first))),
            _ => None,
        }
    })
    .await;
    said.flatten().unwrap_or(Err(Untold::Silent))
}

/// The round `version` was committed in, asked of the node: for a transaction before the
/// rounds the index keeps (an index seeded from a node's state starts at the seed).
pub(super) async fn round_from_node(api: &ApiState, version: u64) -> Result<RoundInfo, Response> {
    let mut before = version;
    let mut kept_from = 1;
    for look in LOOK_BACK {
        let mut from = before.saturating_sub(look).max(kept_from);
        if from >= before {
            break;
        }
        let request = |from: u64| {
            json!({
                "network": api.network.logical_name,
                "from_state_version": from,
                "limit": before - from,
                "sbor_format_options": {"raw": false, "programmatic_json": false},
                "transaction_format_options": {
                    "manifest": false,
                    "blobs": false,
                    "message": false,
                    "balance_changes": false,
                    "raw_system_transaction": false,
                    "raw_notarized_transaction": false,
                    "raw_ledger_transaction": false,
                },
                "substate_format_options": {
                    "raw": false,
                    "hash": false,
                    "typed": false,
                    "previous": false,
                },
            })
        };
        let mut answer = stream(api, request(from)).await;
        // Next to where a node that prunes starts, only what it still has is looked through.
        if let Err(Untold::Pruned(first)) = answer
            && (from + 1..before).contains(&first)
        {
            (from, kept_from) = (first, first);
            answer = stream(api, request(from)).await;
        }
        let answer = answer.map_err(not_told)?;
        if let Some(round) = last_round_in(&answer) {
            return Ok(round);
        }
        before = from;
    }
    Err(internal("the transaction's round is not known"))
}

/// Runs a read of the index off the async threads.
pub(super) async fn read<R: Send + 'static>(
    api: &Arc<ApiState>,
    work: impl FnOnce(&Reading<'_>) -> Result<R, Response> + Send + 'static,
) -> Result<R, Response> {
    let api = Arc::clone(api);
    tokio::task::spawn_blocking(move || work(&Reading::new(&api)))
        .await
        .map_err(|_| internal("the read stopped"))?
}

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
        None => round_from_node(&api, version).await?,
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
            .map_err(|_| internal("the transaction does not read"))
    })
    .await?;
    ok_page(Body {
        ledger_state,
        transaction,
    })
}
