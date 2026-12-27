//! The HTTP adapter: parses a route's JSON body, checks it as the Gateway does, reads the index
//! off the async threads and writes the answer. Error bodies keep the Gateway's shape
//! (`InvalidRequestError` with `validation_errors`, HTTP 400).
//!
//! `at_ledger_state` (which the Gateway's paging pins to the first page's version) is served
//! from the index's history, back to the first version it keeps. What the index keeps only as it
//! is now (which ids a vault holds, where an id is) is served while it is as it was then, and
//! refused once it changed.

use radixd_index_store::Store;
use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use radix_common::network::NetworkDefinition;
use radixd_index_store::Rows;
use serde::Serialize;
use serde_json::Value;

use crate::ledger::{human_duration, tip_round_ms};
use crate::model::LedgerState;

mod account_rules;
mod at_state;
mod deposit_check;
mod details;
mod extensions;
mod kept_transactions;
mod kv;
mod lockers;
mod metadata;
mod packages;

mod entity_routes;
pub(crate) mod errors;
mod nf_routes;
mod node;
mod node_rounds;
mod node_stream;
mod parse;
mod previews;
mod reads;
mod subintent_status;
mod submit;
mod told_page;
mod tx_details;
mod tx_status;
mod tx_stream;
mod uptime;
mod validators;

use crate::http::at_state::current_state;
use crate::http::entity_routes::{
    fungible_vaults, fungibles, non_fungible_ids, non_fungible_vaults, non_fungibles,
};
use crate::http::errors::{failed, internal, not_synced, trace_id};
use crate::http::nf_routes::{minted_ids, non_fungible_data, non_fungible_location};
use crate::http::reads::{Answer, Reading, blocking, ok_page};
use crate::status::{gateway_status, network_configuration};
use crate::submissions::Submissions;

pub use crate::http::node::{CoreApi, NodeAnswer};
pub(crate) use crate::http::previews::AT_ONCE as PREVIEWS_AT_ONCE;

/// What the routes read.
#[derive(Debug)]
pub struct ApiState {
    /// The index.
    pub store: Arc<Store>,
    /// The network it follows: how addresses are written and which are accepted.
    pub network: NetworkDefinition,
    /// How far behind the clock the index's round may be for answers at the top of the
    /// ledger and for construction (the Gateway's 30 s); `None` answers however far behind.
    pub max_lag: Option<std::time::Duration>,
    /// The clock, Unix milliseconds.
    pub now_ms: fn() -> i64,
    /// The node's top as the follower last saw it. When the index holds all of it, the node
    /// is level with the network and the sighting is fresh, a round older than `max_lag` is
    /// a quiet network (rounds that time out without a commit), not an index behind, and the
    /// answer is given; without it the clock alone decides, as in the Gateway.
    pub node_tip: Option<Arc<NodeTip>>,
    /// The node, for what only it can answer (previews); without it those routes fail.
    pub node: Option<Arc<dyn CoreApi>>,
    /// The genesis's last version, kept from the first time the node tells it: it never changes.
    /// `None` inside when the node has pruned its genesis, which it does not get back.
    pub genesis_end: std::sync::OnceLock<Option<u64>>,
}

/// What the follower last saw of the node, shared with the API (see [`ApiState::node_tip`]).
#[derive(Debug)]
pub struct NodeTip {
    top: std::sync::atomic::AtomicU64,
    /// The node's sync target; `u64::MAX` while unknown.
    target: std::sync::atomic::AtomicU64,
    /// When it was seen, Unix ms; 0 for never.
    seen_ms: std::sync::atomic::AtomicI64,
}

/// How far a node's sync target may run ahead of its top and still count as level: peers
/// announce a few versions ahead between commits (measured on mainnet: −16 to +10).
pub const NODE_TARGET_SLACK: u64 = 100;

/// How old a sighting of the node may be and still count (the follower looks every second
/// or less).
pub const NODE_TIP_MAX_AGE_MS: i64 = 10_000;

impl Default for NodeTip {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeTip {
    /// Unknown until the first [`Self::record`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            top: std::sync::atomic::AtomicU64::new(0),
            target: std::sync::atomic::AtomicU64::new(u64::MAX),
            seen_ms: std::sync::atomic::AtomicI64::new(0),
        }
    }

    /// The node had committed up to `top`, syncing towards `target` (`None`: unknown), at
    /// `now_ms`.
    pub fn record(&self, top: u64, target: Option<u64>, now_ms: i64) {
        use std::sync::atomic::Ordering::Release;
        self.top.store(top, Release);
        self.target.store(target.unwrap_or(u64::MAX), Release);
        self.seen_ms.store(now_ms, Release);
    }

    /// Whether an index at `version` holds everything the node had, the node was level with
    /// the network, and that was seen at most [`NODE_TIP_MAX_AGE_MS`] before `now_ms`.
    #[must_use]
    pub fn level_with(&self, version: u64, now_ms: i64) -> bool {
        use std::sync::atomic::Ordering::Acquire;
        let seen = self.seen_ms.load(Acquire);
        let top = self.top.load(Acquire);
        let target = self.target.load(Acquire);
        seen > 0
            && now_ms.saturating_sub(seen) <= NODE_TIP_MAX_AGE_MS
            && version >= top
            && target <= top.saturating_add(NODE_TARGET_SLACK)
    }
}

/// The Gateway's `ReadRequestAcceptableDbLedgerLagSeconds` and
/// `ConstructionRequestsAcceptableDbLedgerLagSeconds` defaults.
pub const MAX_LAG: std::time::Duration = std::time::Duration::from_secs(30);

/// The system clock in Unix milliseconds.
#[must_use]
pub fn system_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Refuses as the Gateway does when the index's round is more than `max_lag` behind the
/// clock: `NotSyncedUpError`, status 500, for a `Read` or a `Construction` request.
fn check_lag(api: &Reading<'_>, request_type: &'static str) -> Result<(), Response> {
    let Some(max) = api.max_lag else {
        return Ok(());
    };
    let tip = match tip_round_ms(&api.store) {
        Ok(Some(ms)) => ms,
        Ok(None) => return Err(not_synced()),
        Err(e) => return Err(failed("the ledger state does not read", e)),
    };
    let now = (api.now_ms)();
    let behind = now.saturating_sub(tip);
    let max_secs = max.as_secs();
    if behind <= i64::try_from(max.as_millis()).unwrap_or(i64::MAX) {
        return Ok(());
    }
    if let Some(node) = api.node_tip
        && let Ok(Some(version)) = api.store.cursor()
        && node.level_with(version, now)
    {
        return Ok(());
    }
    #[derive(Serialize)]
    struct Details {
        #[serde(rename = "type")]
        kind: &'static str,
        request_type: &'static str,
        current_sync_delay_seconds: i64,
        max_allowed_sync_delay_seconds: u64,
    }
    #[derive(Serialize)]
    struct Body {
        message: String,
        code: u16,
        details: Details,
        trace_id: String,
    }
    let body = Body {
        message: format!(
            "The Gateway API cannot return current results as its database is not sufficiently \
             up to date with the Network's Ledger (it is currently {} behind)",
            human_duration(behind)
        ),
        code: 500,
        details: Details {
            kind: "NotSyncedUpError",
            request_type,
            current_sync_delay_seconds: behind / 1000,
            max_allowed_sync_delay_seconds: max_secs,
        },
        trace_id: trace_id(),
    };
    Err((StatusCode::INTERNAL_SERVER_ERROR, axum::Json(body)).into_response())
}

/// `non_fungible_ids`, as the request validation (see [`shapes`]) let them through: 1 to 100
/// strings, none blank.
fn parse_ids(value: &Value) -> Vec<String> {
    value
        .get("non_fungible_ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

async fn construction(State(api): State<Arc<ApiState>>) -> Answer {
    blocking(api, move |api| -> Answer {
        check_lag(api, "Construction")?;
        #[derive(Serialize)]
        struct Body {
            ledger_state: LedgerState,
        }
        let ledger_state = current_state(api)?;
        ok_page(Body { ledger_state })
    })
    .await
}

/// The answer to every request while the index is not open yet (a seed runs in another
/// process): `NotSyncedUpError`, as for an index without ledger state.
#[must_use]
pub fn waiting_for_index() -> Response {
    not_synced()
}

/// The routes this adapter serves.
pub fn router(state: Arc<ApiState>) -> Router {
    let submissions = Arc::<Submissions>::default();
    Router::new()
        .route("/state/entity/page/fungibles", post(fungibles))
        .route("/transaction/construction", post(construction))
        .route("/state/non-fungible/location", post(non_fungible_location))
        .route("/state/non-fungible/data", post(non_fungible_data))
        .route("/state/non-fungible/ids", post(minted_ids))
        .route("/state/key-value-store/keys", post(kv::kv_keys))
        .route("/state/key-value-store/data", post(kv::kv_data))
        .route("/state/entity/page/metadata", post(metadata::metadata))
        .route("/state/entity/details", post(details::details))
        .route(
            "/state/account/page/resource-preferences",
            post(account_rules::resource_preferences),
        )
        .route(
            "/state/account/page/authorized-depositors",
            post(account_rules::authorized_depositors),
        )
        .route("/state/account-locker/page/vaults", post(lockers::vaults))
        .route(
            "/state/account-lockers/touched-at",
            post(lockers::touched_at),
        )
        .route("/state/entity/page/fungible-vaults", post(fungible_vaults))
        .route("/state/entity/page/non-fungibles", post(non_fungibles))
        .route(
            "/state/entity/page/non-fungible-vaults",
            post(non_fungible_vaults),
        )
        .route(
            "/state/entity/page/non-fungible-vault/ids",
            post(non_fungible_ids),
        )
        .route("/state/package/page/blueprints", post(packages::blueprints))
        .route("/state/package/page/codes", post(packages::codes))
        .route("/state/entity/page/schemas", post(packages::schemas))
        .route(
            "/transaction/preview",
            post(previews::preview).layer(DefaultBodyLimit::max(previews::MAX_BODY)),
        )
        .route(
            "/transaction/preview-v2",
            post(previews::preview_v2).layer(DefaultBodyLimit::max(previews::MAX_BODY)),
        )
        .route(
            "/transaction/submit",
            post(submit::submit).layer(submit::layer(Arc::clone(&submissions))),
        )
        .route(
            "/transaction/committed-details",
            post(tx_details::committed_details),
        )
        .route(
            "/stream/transactions",
            post(tx_stream::transactions).layer(Extension(Arc::<
                kept_transactions::KeptTransactions,
            >::default())),
        )
        .route(
            "/state/validators/list",
            post(validators::validators_list)
                .layer(Extension(Arc::<validators::Newest>::default())),
        )
        .route(
            "/statistics/validators/uptime",
            post(uptime::validators_uptime),
        )
        .route(
            "/extensions/entities-by-role-requirement/page",
            post(extensions::role_requirement_page),
        )
        .route(
            "/extensions/entities-by-role-requirement/lookup",
            post(extensions::role_requirement_lookup),
        )
        .route(
            "/extensions/implicit-requirements/lookup",
            post(extensions::implicit_requirements),
        )
        .route(
            "/extensions/resource-holders/page",
            post(extensions::resource_holders),
        )
        .route(
            "/transaction/status",
            post(tx_status::status).layer(Extension(submissions)),
        )
        .route(
            "/transaction/subintent-status",
            post(subintent_status::subintent_status),
        )
        .route(
            "/transaction/account-deposit-pre-validation",
            post(deposit_check::pre_validation),
        )
        .route("/status/gateway-status", post(status))
        .route("/status/network-configuration", post(configuration))
        .with_state(state)
}

/// One validation error, as the Gateway lists them.
#[derive(Debug, Serialize)]
struct ValidationError {
    path: String,
    errors: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ErrorDetails {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    validation_errors: Vec<ValidationError>,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    message: String,
    code: u16,
    details: ErrorDetails,
    trace_id: String,
}

async fn status(State(api): State<Arc<ApiState>>) -> Answer {
    blocking(api, move |api| -> Answer {
        let state = current_state(api)?;
        ok_page(gateway_status(state))
    })
    .await
}

async fn configuration(State(api): State<Arc<ApiState>>) -> Answer {
    let config = network_configuration(&api.network)
        .map_err(|_| internal("a well-known address does not encode"))?;
    ok_page(config)
}

#[cfg(test)]
mod tests;
