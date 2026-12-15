//! The HTTP adapter: parses a route's JSON body, checks it as the Gateway does, reads the index
//! off the async threads and writes the answer. Error bodies keep the Gateway's shape
//! (`InvalidRequestError` with `validation_errors`, HTTP 400).
//!
//! `at_ledger_state` (which the Gateway's paging pins to the first page's version) is served
//! when the entity is as it was then: no vault of it created or written since, and no
//! transaction since changing its balances. The answer is then the current one with that
//! version's ledger state. Otherwise it is refused: historical reads of changed entities are
//! not built yet.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::network::NetworkDefinition;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::Store;
use serde::Serialize;
use serde_json::Value;

use crate::at_ledger::{self, At, Unresolved};
use crate::fungibles::{
    FungiblesRequest, PAGE_SIZE, VaultRow, page_from_rows, unchanged_since, vault_rows,
    vault_rows_at, vaults_page_from_rows,
};
use crate::ledger::{human_duration, ledger_state, ledger_state_at, tip_round_ms};
use crate::location::{holder, locate};
use crate::minted::minted_page;
use crate::model::{
    LedgerState, NonFungibleDataResponse, NonFungibleIdsCollection, NonFungibleIdsResponse,
    NonFungibleLocationPage,
};
use crate::nf_data::{DataError, id_type, id_type_name, read_data};
use crate::non_fungibles::{
    NonFungiblesRequest, ids_page, non_fungibles_page, resource_vaults_page,
};
use crate::shapes;
use kv::first_not_yet_created;

#[path = "http_account_rules.rs"]
mod account_rules;
#[path = "http_details.rs"]
mod details;
#[path = "http_kv.rs"]
mod kv;
#[path = "http_lockers.rs"]
mod lockers;
#[path = "http_metadata.rs"]
mod metadata;
#[path = "http_packages.rs"]
mod packages;

#[path = "http_entity_routes.rs"]
mod entity_routes;
#[path = "http_errors.rs"]
mod errors;
#[path = "http_nf_routes.rs"]
mod nf_routes;
#[path = "http_parse.rs"]
mod parse;
#[path = "http_reads.rs"]
mod reads;
use entity_routes::*;
use errors::*;
use nf_routes::*;
use parse::*;
use reads::*;

use crate::status::{gateway_status, network_configuration};

/// What the routes read.
#[derive(Debug)]
pub struct ApiState {
    pub store: Arc<Store>,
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
fn check_lag(api: &ApiState, request_type: &'static str) -> Result<(), Response> {
    let Some(max) = api.max_lag else {
        return Ok(());
    };
    let tip = match tip_round_ms(&api.store) {
        Ok(Some(ms)) => ms,
        Ok(None) => return Err(not_synced()),
        Err(_) => return Err(internal("the ledger state does not read")),
    };
    let now = (api.now_ms)();
    let behind = now.saturating_sub(tip);
    let max_secs = max.as_secs();
    if behind <= i64::try_from(max.as_millis()).unwrap_or(i64::MAX) {
        return Ok(());
    }
    if let Some(node) = &api.node_tip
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

/// `non_fungible_ids`: 1 to 100 non-empty strings (the Gateway's `MaxPageSize`).
fn parse_ids(value: &Value) -> Result<Vec<String>, Response> {
    let Some(ids) = value.get("non_fungible_ids") else {
        return Err(invalid(one(
            "non_fungible_ids",
            "Required property 'non_fungible_ids' not found in JSON.",
        )));
    };
    if ids.is_null() {
        return Err(invalid(one(
            "NonFungibleIds",
            "'Non Fungible Ids' must not be empty.",
        )));
    }
    let Some(ids) = ids.as_array() else {
        return Err(invalid(one(
            "non_fungible_ids",
            "The JSON value could not be converted to a list of strings.",
        )));
    };
    if ids.is_empty() {
        return Err(invalid(one(
            "NonFungibleIds",
            "'Non Fungible Ids' must not be empty.",
        )));
    }
    if ids.len() > PAGE_SIZE {
        return Err(invalid(one(
            "NonFungibleIds.Count",
            format!("'Non Fungible Ids Count' must be less than or equal to '{PAGE_SIZE}'."),
        )));
    }
    ids.iter()
        .enumerate()
        .map(|(i, id)| match id.as_str() {
            Some(text) if !text.is_empty() => Ok(text.to_owned()),
            _ => Err(invalid(one(
                &format!("NonFungibleIds[{i}]"),
                "'Non Fungible Ids' must not be empty.",
            ))),
        })
        .collect()
}

async fn construction(State(api): State<Arc<ApiState>>) -> Response {
    blocking(move || {
        if let Err(refusal) = check_lag(&api, "Construction") {
            return refusal;
        }
        match ledger_state(&api.store, &api.network.logical_name) {
            Ok(Some(state)) => {
                #[derive(Serialize)]
                struct Body {
                    ledger_state: LedgerState,
                }
                (
                    StatusCode::OK,
                    axum::Json(Body {
                        ledger_state: state,
                    }),
                )
                    .into_response()
            }
            Ok(None) => not_synced(),
            Err(_) => internal("the ledger state does not read"),
        }
    })
    .await
}

/// The routes this adapter serves.
pub fn router(state: Arc<ApiState>) -> Router {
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

async fn status(State(api): State<Arc<ApiState>>) -> Response {
    blocking(
        move || match ledger_state(&api.store, &api.network.logical_name) {
            Ok(Some(state)) => (StatusCode::OK, axum::Json(gateway_status(state))).into_response(),
            Ok(None) => not_synced(),
            Err(_) => internal("the ledger state does not read"),
        },
    )
    .await
}

async fn configuration(State(api): State<Arc<ApiState>>) -> Response {
    match network_configuration(&api.network) {
        Ok(config) => (StatusCode::OK, axum::Json(config)).into_response(),
        Err(_) => internal("a well-known address does not encode"),
    }
}

fn not_readable(at: u64, current: &LedgerState) -> String {
    if at > current.state_version {
        format!(
            "state version {at} is not reached yet (the index is at {})",
            current.state_version
        )
    } else {
        format!(
            "state version {at} cannot be read here: the entity changed since, or the version is before the index's history (historical reads of changed entities are not available yet)"
        )
    }
}

#[cfg(test)]
mod tests;
