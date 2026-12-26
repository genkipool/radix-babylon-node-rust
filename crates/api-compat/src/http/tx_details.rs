//! `/transaction/committed-details`: where an intent is committed and what its transaction did,
//! both asked of the node, with what the index knows of the entities it touched.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radixd_index_store::Rows as _;
use radixd_indexer::round_at;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::errors::{failed, internal, transaction_not_found, unread};
use crate::http::node::{NO_NODE, message_in, on_its_own_thread, refused};
use crate::http::node_rounds::NodeRounds;
use crate::http::parse::{decode_intent, parse_at_version, parse_body};
use crate::http::reads::{Answer, Reading, ok_page};
use crate::http::tx_status::committed;
use crate::model::LedgerState;
use crate::shapes;
use crate::tx_details::{Context, OptIns, take};

/// The longest answer waited for: the largest transactions take the node a second or two.
const WITHIN: Duration = Duration::from_secs(10);

/// How many transactions the node is asked for at once for this API; more wait, holding no
/// thread.
pub(super) const AT_ONCE: usize = 8;
static TRANSACTIONS: Semaphore = Semaphore::const_new(AT_ONCE);

/// Why the node's stream gave no transactions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Untold {
    /// It has pruned some of what was asked for: the first version it still has.
    Pruned(u64),
    /// It gave nothing of use: why, for the operator.
    Unusable(String),
}

impl Untold {
    /// Its answer is not what this API knows how to read.
    pub(super) fn unread(why: impl std::fmt::Display) -> Self {
        Self::Unusable(format!("its answer does not read: {why}"))
    }

    /// Why, for the operator.
    fn in_words(self) -> String {
        match self {
            Self::Unusable(why) => why,
            Self::Pruned(first) => {
                format!("it has pruned that version; the first it still has is {first}")
            }
        }
    }
}

/// The answer to a client whose transactions the node did not give.
pub(super) fn not_told(why: Untold) -> Response {
    failed("the node did not give the transaction", why.in_words())
}

/// The first version a node that has pruned still has, as its `410 Gone` tells it: the only
/// number of its message.
fn first_kept(refusal: &[u8]) -> Option<u64> {
    message_in(refusal)?
        .split(' ')
        .find_map(|word| word.parse().ok())
}

/// What the node's stream answers `request` with.
pub(super) async fn stream(api: &ApiState, request: Value) -> Result<Value, Untold> {
    ask(api, "/core/stream/transactions", request).await
}

/// What the node answers `request` with at `path`.
pub(super) async fn ask<R: DeserializeOwned + Send + 'static>(
    api: &ApiState,
    path: &'static str,
    request: Value,
) -> Result<R, Untold> {
    let node = api
        .node
        .clone()
        .ok_or_else(|| Untold::Unusable(NO_NODE.into()))?;
    let request = request.to_string();
    let said = on_its_own_thread(&TRANSACTIONS, move || {
        let (status, body) = node
            .post(path, request.as_bytes(), WITHIN)
            .map_err(Untold::Unusable)?;
        if status == 200 {
            return serde_json::from_slice(&body).map_err(Untold::unread);
        }
        match (status, first_kept(&body)) {
            (410, Some(first)) => Err(Untold::Pruned(first)),
            _ => Err(Untold::Unusable(refused(status, &body))),
        }
    })
    .await;
    said.map_err(Untold::Unusable)?
}

/// The error of a transaction whose round neither the index nor the node tells.
pub(super) fn no_round() -> Response {
    internal("the transaction's round is not known")
}

/// Runs a read of the index off the async threads.
pub(super) async fn read<R: Send + 'static>(
    api: &Arc<ApiState>,
    work: impl FnOnce(&Reading<'_>) -> Result<R, Response> + Send + 'static,
) -> Result<R, Response> {
    let api = Arc::clone(api);
    tokio::task::spawn_blocking(crate::cost::measured(move || work(&Reading::new(&api))))
        .await
        .map_err(|e| failed("the read stopped", e))?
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

#[cfg(test)]
#[test]
fn a_node_that_pruned_a_transaction_is_told_in_words() {
    let why = Untold::Pruned(47).in_words();
    assert!(why.ends_with("the first it still has is 47"), "{why}");
    assert_eq!(Untold::Unusable("refused".into()).in_words(), "refused");
}
