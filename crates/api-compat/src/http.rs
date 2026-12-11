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

async fn non_fungible_location(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateNonFungibleLocationRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (resource, resource_address) = match parse_address(&value, RESOURCE_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
        return invalid_entity(&resource_address);
    }
    let ids = match parse_ids(&value) {
        Ok(ids) => ids,
        Err(refusal) => return refusal,
    };
    let at_version = match parse_at_version(&value) {
        Ok(at) => at,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let network = &api.network.logical_name;
        let current = match ledger_state(&api.store, network) {
            Ok(Some(state)) => state,
            Ok(None) => return not_synced(),
            Err(_) => return internal("the ledger state does not read"),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let items = match locate(&api.store, &enc, &resource, &ids) {
            Ok(items) => items,
            Err(_) => return internal("the index does not read"),
        };
        let state = match at_version {
            None => {
                if let Err(refusal) = check_lag(&api, "Read") {
                    return refusal;
                }
                current
            }
            Some(at) if at == current.state_version => current,
            Some(at) => {
                // Only the current location is kept: an earlier version is answered while no
                // asked id has moved since.
                let then = match ledger_state_at(&api.store, network, at) {
                    Ok(then) => then.filter(|_| at < current.state_version),
                    Err(_) => return internal("the ledger state does not read"),
                };
                let moved = items.iter().any(|i| i.last_updated_at_state_version > at);
                match then {
                    Some(then) if !moved => then,
                    _ => {
                        let asked = [(&resource, resource_address.as_str())];
                        return first_not_yet_created(&api, &asked, at_version).unwrap_or_else(
                            || invalid(one("AtLedgerState", not_readable(at, &current))),
                        );
                    }
                }
            }
        };
        let page = NonFungibleLocationPage {
            ledger_state: state,
            resource_address,
            non_fungible_ids: items,
        };
        (StatusCode::OK, axum::Json(page)).into_response()
    })
    .await
}

/// Each asked id's data at a version. Data writes are kept with their versions, so a version is
/// read as it was unless an asked id's state then is only known from later (seeded ids).
async fn non_fungible_data(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateNonFungibleDataRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (resource, resource_address) = match parse_address(&value, RESOURCE_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
        return invalid_entity(&resource_address);
    }
    let ids = match parse_ids(&value) {
        Ok(ids) => ids,
        Err(refusal) => return refusal,
    };
    let at_version = match parse_at_version(&value) {
        Ok(at) => at,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let network = &api.network.logical_name;
        let current = match ledger_state(&api.store, network) {
            Ok(Some(state)) => state,
            Ok(None) => return not_synced(),
            Err(_) => return internal("the ledger state does not read"),
        };
        let state = match at_version {
            None => {
                if let Err(refusal) = check_lag(&api, "Read") {
                    return refusal;
                }
                current.clone()
            }
            Some(at) if at == current.state_version => current.clone(),
            Some(at) => match ledger_state_at(&api.store, network, at) {
                Ok(Some(then)) => then,
                Ok(None) => {
                    let asked = [(&resource, resource_address.as_str())];
                    return first_not_yet_created(&api, &asked, at_version).unwrap_or_else(|| {
                        invalid(one("AtLedgerState", not_readable(at, &current)))
                    });
                }
                Err(_) => return internal("the ledger state does not read"),
            },
        };
        let kind = match id_type(&api.store, &resource) {
            Ok(kind) => kind,
            Err(_) => return entity_not_found(&resource_address),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let items = match read_data(&api.store, &enc, &resource, &ids, state.state_version) {
            Ok(items) => items,
            Err(DataError::Unknowable) => {
                return invalid(one(
                    "AtLedgerState",
                    not_readable(state.state_version, &current),
                ));
            }
            Err(_) => return internal("the index does not read"),
        };
        let answer = NonFungibleDataResponse {
            ledger_state: state,
            resource_address,
            non_fungible_id_type: id_type_name(kind),
            non_fungible_ids: items,
        };
        (StatusCode::OK, axum::Json(answer)).into_response()
    })
    .await
}

/// A resource's ids in mint order. Mints only add rows, so every version the index has a
/// ledger state for is read as it was.
async fn minted_ids(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateNonFungibleIdsRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (resource, resource_address) = match parse_address(&value, RESOURCE_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
        return invalid_entity(&resource_address);
    }
    let limit = match parse_limit(&value) {
        Ok(limit) => limit,
        Err(refusal) => return refusal,
    };
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let network = &api.network.logical_name;
        let current = match ledger_state(&api.store, network) {
            Ok(Some(state)) => state,
            Ok(None) => return not_synced(),
            Err(_) => return internal("the ledger state does not read"),
        };
        let state = match at_version {
            None => {
                if let Err(refusal) = check_lag(&api, "Read") {
                    return refusal;
                }
                current
            }
            Some(at) if at == current.state_version => current,
            Some(at) => match ledger_state_at(&api.store, network, at) {
                Ok(Some(then)) => then,
                Ok(_) => {
                    let asked = [(&resource, resource_address.as_str())];
                    return first_not_yet_created(&api, &asked, at_version).unwrap_or_else(|| {
                        invalid(one("AtLedgerState", not_readable(at, &current)))
                    });
                }
                Err(_) => return internal("the ledger state does not read"),
            },
        };
        match minted_page(
            &api.store,
            &resource,
            state.state_version,
            (cursor.as_deref(), limit),
        ) {
            Ok((total_count, items, next_cursor)) => {
                let page = NonFungibleIdsResponse {
                    ledger_state: state,
                    resource_address,
                    non_fungible_ids: NonFungibleIdsCollection {
                        total_count,
                        next_cursor,
                        items,
                    },
                };
                (StatusCode::OK, axum::Json(page)).into_response()
            }
            Err(_) => internal("the index does not read"),
        }
    })
    .await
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

/// Distinct per answer, in the W3C trace-context shape the Gateway uses.
fn trace_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("00-{started:032x}-{n:016x}-00")
}

fn invalid(errors: Vec<ValidationError>) -> Response {
    let body = ErrorBody {
        message: "One or more validation errors occurred".into(),
        code: 400,
        details: ErrorDetails {
            kind: "InvalidRequestError",
            validation_errors: errors,
        },
        trace_id: trace_id(),
    };
    (StatusCode::BAD_REQUEST, axum::Json(body)).into_response()
}

/// A refusal in the Gateway's `InvalidRequestException.FromOtherError` form: not a validation
/// error, so another message and the path "?".
fn other_error(text: String) -> Response {
    let body = ErrorBody {
        message: "One or more errors occurred".into(),
        code: 400,
        details: ErrorDetails {
            kind: "InvalidRequestError",
            validation_errors: one("?", text),
        },
        trace_id: trace_id(),
    };
    (StatusCode::BAD_REQUEST, axum::Json(body)).into_response()
}

fn one(path: &str, error: impl Into<String>) -> Vec<ValidationError> {
    vec![ValidationError {
        path: path.into(),
        errors: vec![error.into()],
    }]
}

fn internal(what: &str) -> Response {
    let body = ErrorBody {
        message: format!("Internal server error: {what}"),
        code: 500,
        details: ErrorDetails {
            kind: "InternalServerError",
            validation_errors: Vec::new(),
        },
        trace_id: trace_id(),
    };
    (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(body)).into_response()
}

fn not_synced() -> Response {
    let body = ErrorBody {
        message: "The index has no ledger state yet".into(),
        code: 503,
        details: ErrorDetails {
            kind: "NotSyncedUpError",
            validation_errors: Vec::new(),
        },
        trace_id: trace_id(),
    };
    (StatusCode::SERVICE_UNAVAILABLE, axum::Json(body)).into_response()
}

/// ASP.NET's answer to an action that returns null (the Gateway's queriers do for an empty
/// page of some collections): a bare 404 in the RFC 9457 problem form.
fn null_result() -> Response {
    let body = serde_json::json!({
        "type": "https://tools.ietf.org/html/rfc9110#section-15.5.5",
        "title": "Not Found",
        "status": 404,
        "traceId": trace_id(),
    });
    (
        StatusCode::NOT_FOUND,
        [(
            axum::http::header::CONTENT_TYPE,
            "application/problem+json; charset=utf-8",
        )],
        body.to_string(),
    )
        .into_response()
}

fn invalid_entity(address: &str) -> Response {
    entity_refusal(
        StatusCode::BAD_REQUEST,
        "Invalid entity",
        "InvalidEntityError",
        address,
    )
}

/// The Gateway's refusal of an address it holds no entity for.
fn entity_not_found(address: &str) -> Response {
    entity_refusal(
        StatusCode::NOT_FOUND,
        "Entity not found",
        "EntityNotFoundError",
        address,
    )
}

fn entity_refusal(
    status: StatusCode,
    message: &'static str,
    kind: &'static str,
    address: &str,
) -> Response {
    #[derive(Serialize)]
    struct Details<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        address: &'a str,
    }
    #[derive(Serialize)]
    struct Body<'a> {
        message: &'static str,
        code: u16,
        details: Details<'a>,
        trace_id: String,
    }
    let body = Body {
        message,
        code: status.as_u16(),
        details: Details { kind, address },
        trace_id: trace_id(),
    };
    (status, axum::Json(body)).into_response()
}

/// The body as the Gateway reads and validates a `T` (see [`shapes`]): the model as JSON, or
/// its 400 with every ModelState error.
fn parse_body<T: shapes::Shape>(
    body: &[u8],
    network: &NetworkDefinition,
) -> Result<Value, Response> {
    let cx = crate::validation::Context {
        hrp_suffix: &network.hrp_suffix,
        now_ms: system_now_ms(),
    };
    shapes::read::<T>(body, &cx).map_err(|refusals| {
        invalid(
            refusals
                .into_iter()
                .map(|(path, errors)| ValidationError { path, errors })
                .collect(),
        )
    })
}

/// An address field: its name in the JSON, its path in the Gateway's messages and its name in
/// words ("Resource Address").
type AddressField = (&'static str, &'static str, &'static str);
const ADDRESS: AddressField = ("address", "Address", "Address");
const RESOURCE_ADDRESS: AddressField = ("resource_address", "ResourceAddress", "Resource Address");
const VAULT_ADDRESS: AddressField = ("vault_address", "VaultAddress", "Vault Address");

/// A required address field, refused as the Gateway's validators refuse it: null or blank is
/// "empty" (blank is also not an address), an address of another network says so.
fn parse_address(
    value: &Value,
    (field, path, words): AddressField,
    network: &NetworkDefinition,
) -> Result<(NodeId, String), Response> {
    let Some(address) = value.get(field) else {
        return Err(invalid(one(
            field,
            format!("Required property '{field}' not found in JSON."),
        )));
    };
    let empty = format!("'{words}' must not be empty.");
    let not_bech32 = format!("'{path}' must be a valid Bech32M-encoded RadixAddress.");
    let address = match address {
        Value::String(text) if text.trim().is_empty() => {
            return Err(invalid(vec![ValidationError {
                path: path.into(),
                errors: vec![empty, not_bech32],
            }]));
        }
        Value::String(text) => text,
        // The shape check lets only strings and null through.
        _ => return Err(invalid(one(path, empty))),
    };
    Ok((decode_address(address, path, network)?, address.to_owned()))
}

/// An address's node, refused as the Gateway's `RadixAddressValidator` refuses it (`path` both
/// where and what in its messages).
fn decode_address(
    address: &str,
    path: &str,
    network: &NetworkDefinition,
) -> Result<NodeId, Response> {
    let not_bech32 = format!("'{path}' must be a valid Bech32M-encoded RadixAddress.");
    let Ok((_, bytes)) = AddressBech32Decoder::new(network).validate_and_decode(address) else {
        let elsewhere = [
            NetworkDefinition::mainnet(),
            NetworkDefinition::stokenet(),
            NetworkDefinition::simulator(),
        ]
        .iter()
        .any(|n| {
            AddressBech32Decoder::new(n)
                .validate_and_decode(address)
                .is_ok()
        });
        let message = if elsewhere {
            format!(
                "'{path}' doesn't belong to this network. Expected network Hrp suffix: {}",
                network.hrp_suffix
            )
        } else {
            not_bech32
        };
        return Err(invalid(one(path, message)));
    };
    let bad = || {
        invalid(one(
            path,
            format!("'{path}' must be a valid Bech32M-encoded RadixAddress."),
        ))
    };
    Ok(NodeId(bytes.try_into().map_err(|_| bad())?))
}

/// `at_ledger_state`: absent or null for the top, else the selector the request validation let
/// through, taken in the Gateway's order (`LedgerStateQuerier.GetLedgerState`): a
/// `state_version` above 0, an epoch and round, an epoch, or a timestamp. A version that is not
/// a whole number, is 0 or below, or does not fit, is refused, never read as "the top".
fn parse_at_version(value: &Value) -> Result<Option<At>, Response> {
    let selector = match value.get("at_ledger_state") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(selector)) => selector,
        Some(_) => {
            return Err(invalid(one(
                "at_ledger_state",
                "The JSON value could not be converted to LedgerStateSelector.",
            )));
        }
    };
    let given = |k: &str| selector.get(k).filter(|v| !v.is_null());
    let positive = |k: &str| given(k).and_then(Value::as_u64).filter(|&n| n > 0);
    if given("state_version").is_none() {
        match (positive("epoch"), positive("round"), given("timestamp")) {
            (Some(epoch), Some(round), _) => return Ok(Some(At::EpochRound(epoch, round))),
            (Some(epoch), None, _) => return Ok(Some(At::Epoch(epoch))),
            (None, _, Some(Value::String(text))) => {
                return match crate::newtonsoft::date_ms(text) {
                    Some(ms) => Ok(Some(At::Timestamp(ms))),
                    None => Err(invalid(one(
                        "at_ledger_state.timestamp",
                        "The JSON value could not be converted to System.Nullable`1[System.DateTime].",
                    ))),
                };
            }
            _ => {}
        }
    }
    match selector.get("state_version") {
        None | Some(Value::Null) => Err(invalid(one(
            "AtLedgerState",
            "The property was not either (A) missing; (B) with only a State Version; (C) with \
             only a Timestamp; (D) with only an Epoch; or (E) with only an Epoch and Round",
        ))),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(v) if v > 0 => Ok(u64::try_from(v).ok().map(At::Version)),
            Some(_) => Err(invalid(one(
                "AtLedgerState.StateVersion",
                "'State Version' must be greater than '0'.",
            ))),
            None => Err(invalid(one(
                "at_ledger_state.state_version",
                "The JSON value could not be converted to System.Int64.",
            ))),
        },
        Some(_) => Err(invalid(one(
            "at_ledger_state.state_version",
            "The JSON value could not be converted to System.Int64.",
        ))),
    }
}

/// The version an `at_ledger_state` selector names (`None`: the top), read from the index's
/// rounds; refused as the Gateway refuses it, or, before the rounds the index keeps, as any
/// version before its history.
fn resolve_at(api: &ApiState, at: Option<At>) -> Result<Option<u64>, Response> {
    let Some(at) = at else {
        return Ok(None);
    };
    let tip = match api.store.cursor() {
        Ok(Some(tip)) => tip,
        Ok(None) => return Err(not_synced()),
        Err(_) => return Err(internal("the index does not read")),
    };
    match at_ledger::resolve(&api.store, at, tip) {
        Ok(version) => Ok(Some(version)),
        Err(Unresolved::Gateway(text)) => Err(other_error(text)),
        Err(Unresolved::BeforeHistory(text)) => Err(invalid(one("AtLedgerState", text))),
        Err(Unresolved::NoRounds) => Err(not_synced()),
        Err(Unresolved::Store(_) | Unresolved::BadRound) => {
            Err(internal("the index's rounds do not read"))
        }
    }
}

/// `cursor` and `at_ledger_state.state_version`; the Gateway wants the version with a cursor.
///
/// `limit_per_page` is checked here too: every page route refuses one at 0 or below, though
/// only the ids page reads it (the others hold 100 items whatever it asks, as the Gateway's).
fn parse_paging(value: &Value) -> Result<(Option<String>, Option<At>), Response> {
    parse_limit(value)?;
    let cursor = match value.get("cursor") {
        // An empty cursor is no cursor, as at the Gateway.
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if c.is_empty() => None,
        Some(Value::String(c)) => Some(c.clone()),
        Some(_) => {
            return Err(invalid(one(
                "Cursor",
                "'Cursor' must be Base64-encoded value.",
            )));
        }
    };
    let at_version = parse_at_version(value)?;
    if cursor.is_some() && at_version.is_none() {
        return Err(invalid(one(
            "AtLedgerState",
            "AtLedgerState.StateVersion is required if cursor is provided",
        )));
    }
    Ok((cursor, at_version))
}

/// The ledger state to answer at, with the entity's vaults; an earlier version only while the
/// entity is as it was then (the answer is then the current one with that version's state).
fn read_entity(
    api: &ApiState,
    (owner, asked): (&NodeId, &[(&NodeId, &str)]),
    at_version: Option<u64>,
    (kind, ids): (EntityType, bool),
) -> Result<(LedgerState, Vec<VaultRow>), Response> {
    let network = &api.network.logical_name;
    let current = match ledger_state(&api.store, network) {
        Ok(Some(state)) => state,
        Ok(None) => return Err(not_synced()),
        Err(_) => return Err(internal("the ledger state does not read")),
    };
    if at_version.is_none() {
        check_lag(api, "Read")?;
    }
    let state = match at_version {
        None => current.clone(),
        Some(at) if at == current.state_version => current.clone(),
        Some(at) => {
            let then = ledger_state_at(&api.store, network, at)
                .map_err(|_| internal("the ledger state does not read"))?;
            match then.filter(|_| at < current.state_version) {
                Some(then) => then,
                None => {
                    return Err(
                        first_not_yet_created(api, asked, at_version).unwrap_or_else(|| {
                            invalid(one("AtLedgerState", not_readable(at, &current)))
                        }),
                    );
                }
            }
        }
    };
    let rows = rows_at(api, owner, (kind, ids), state.state_version, &current)?;
    Ok((state, rows))
}

/// The entity's vaults of `kind` at version `at` (`current` the index's top): the current rows
/// while the entity is as it was then; else their history (balances, and counts of ids); else
/// refused. `ids`: the answer lists non-fungible ids, which the history does not keep.
fn rows_at(
    api: &ApiState,
    owner: &NodeId,
    (kind, ids): (EntityType, bool),
    at: u64,
    current: &LedgerState,
) -> Result<Vec<VaultRow>, Response> {
    // The Gateway leaves an entity's royalty vault out of its resources.
    let royalty = crate::details_state::royalty_vault(&api.store, owner, current.state_version)
        .map_err(|_| internal("the index does not read"))?;
    let rows = rows_at_all(api, owner, (kind, ids), at, current)?;
    Ok(rows
        .into_iter()
        .filter(|row| Some(row.vault) != royalty)
        .collect())
}

fn rows_at_all(
    api: &ApiState,
    owner: &NodeId,
    (kind, ids): (EntityType, bool),
    at: u64,
    current: &LedgerState,
) -> Result<Vec<VaultRow>, Response> {
    let rows =
        vault_rows(&api.store, owner, kind).map_err(|_| internal("the index does not read"))?;
    if at == current.state_version {
        return Ok(rows);
    }
    let refused = || invalid(one("AtLedgerState", not_readable(at, current)));
    let unchanged = unchanged_since(&api.store, owner, &rows, at)
        .map_err(|_| internal("the index does not read"))?;
    if unchanged {
        return Ok(rows);
    }
    // The history keeps each vault's balance (for non-fungible vaults, its count of ids), not
    // which ids it held: an answer that lists them is refused.
    if ids && kind == EntityType::InternalNonFungibleVault {
        return Err(refused());
    }
    match vault_rows_at(&api.store, owner, kind, at) {
        Ok(Some(rows_then)) => Ok(rows_then),
        Ok(None) => Err(refused()),
        Err(_) => Err(internal("the index does not read")),
    }
}

/// `aggregation_level`, as read and validated (its enum's number): `Vault` (2) or else `Global`
/// (the default, and what `/state/entity/details`, which does not validate it, makes of any
/// other number).
fn parse_level(value: &Value) -> bool {
    value.get("aggregation_level").and_then(Value::as_i64) == Some(2)
}

/// A page answered with each item's resource's `explicit_metadata` when keys are asked, as the
/// Gateway's `EntityStateQuerier` adds them (`MetadataMultiLookupQuery` at the page's version).
fn page_with_metadata<P: Serialize>(
    api: &ApiState,
    enc: &AddressBech32Encoder,
    page: P,
    keys: Option<&details::Keys>,
    at: u64,
) -> Response {
    let Some(keys) = keys else {
        return (StatusCode::OK, axum::Json(page)).into_response();
    };
    let Ok(mut body) = serde_json::to_value(page) else {
        return internal("an answer does not write");
    };
    let items = match body.get_mut("items").map(Value::take) {
        Some(Value::Array(items)) => items,
        _ => return internal("a page without items"),
    };
    let dec = AddressBech32Decoder::new(&api.network);
    match details::with_resource_metadata(api, (enc, &dec), items, Some(keys), at) {
        Ok(items) => {
            body["items"] = Value::Array(items);
            (StatusCode::OK, axum::Json(body)).into_response()
        }
        Err(refusal) => refusal,
    }
}

fn bad_cursor() -> Response {
    invalid(one("Cursor", "'Cursor' must be Base64-encoded value."))
}

/// Runs a read off the async threads.
async fn blocking(read: impl FnOnce() -> Response + Send + 'static) -> Response {
    tokio::task::spawn_blocking(read)
        .await
        .unwrap_or_else(|_| internal("the read stopped"))
}

async fn fungibles(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityFungiblesPageRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (owner, address) = match parse_address(&value, ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let per_vault = parse_level(&value);
    let explicit = match details::parse_explicit(&value) {
        Ok(keys) => keys,
        Err(refusal) => return refusal,
    };
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let (state, rows) = match read_entity(
            &api,
            (&owner, &[(&owner, &address)]),
            at_version,
            (EntityType::InternalFungibleVault, false),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let request = FungiblesRequest {
            owner,
            address: &address,
            per_vault,
            cursor: cursor.as_deref(),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let at = state.state_version;
        match page_from_rows(rows, &enc, state, &request) {
            Ok(page) => page_with_metadata(&api, &enc, page, explicit.as_ref(), at),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}

async fn non_fungibles(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityNonFungiblesPageRequest>(&body, &api.network)
    {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (owner, address) = match parse_address(&value, ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let per_vault = parse_level(&value);
    let explicit = match details::parse_explicit(&value) {
        Ok(keys) => keys,
        Err(refusal) => return refusal,
    };
    let include_ids = value
        .get("opt_ins")
        .and_then(|o| o.get("non_fungible_include_nfids"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let (state, rows) = match read_entity(
            &api,
            (&owner, &[(&owner, &address)]),
            at_version,
            (
                EntityType::InternalNonFungibleVault,
                per_vault && include_ids,
            ),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let request = NonFungiblesRequest {
            address: &address,
            per_vault,
            include_ids,
            cursor: cursor.as_deref(),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let at = state.state_version;
        match non_fungibles_page(&api.store, rows, &enc, state, &request) {
            Ok(page) => page_with_metadata(&api, &enc, page, explicit.as_ref(), at),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}

/// An entity and its address as asked.
type Named = (NodeId, String);

/// `address` and `resource_address`, the resource a non-fungible one (else `InvalidEntityError`).
fn parse_owner_and_nf_resource(value: &Value, api: &ApiState) -> Result<(Named, Named), Response> {
    let owner = parse_address(value, ADDRESS, &api.network)?;
    let (resource, resource_address) = parse_address(value, RESOURCE_ADDRESS, &api.network)?;
    if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
        return Err(invalid_entity(&resource_address));
    }
    Ok((owner, (resource, resource_address)))
}

async fn non_fungible_vaults(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityNonFungibleResourceVaultsPageRequest>(
        &body,
        &api.network,
    ) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let ((owner, address), (resource, resource_address)) =
        match parse_owner_and_nf_resource(&value, &api) {
            Ok(parsed) => parsed,
            Err(refusal) => return refusal,
        };
    let include_ids = value
        .get("opt_ins")
        .and_then(|o| o.get("non_fungible_include_nfids"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let (state, rows) = match read_entity(
            &api,
            (
                &owner,
                &[(&owner, &address), (&resource, &resource_address)],
            ),
            at_version,
            (EntityType::InternalNonFungibleVault, include_ids),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let enc = AddressBech32Encoder::new(&api.network);
        match resource_vaults_page(
            &api.store,
            rows,
            &enc,
            state,
            (&owner, &resource),
            (cursor.as_deref(), include_ids),
        ) {
            Ok(page) => (StatusCode::OK, axum::Json(page)).into_response(),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}

/// `limit_per_page`: 100 when absent, at most 100, and above 0 (the Gateway's validator).
fn parse_limit(value: &Value) -> Result<usize, Response> {
    match value.get("limit_per_page") {
        None | Some(Value::Null) => Ok(PAGE_SIZE),
        Some(limit) => match limit.as_i64() {
            Some(n) if n > 0 => Ok(usize::try_from(n).map_or(PAGE_SIZE, |n| n.min(PAGE_SIZE))),
            _ => Err(invalid(one(
                "LimitPerPage",
                "'Limit Per Page' must be greater than '0'.",
            ))),
        },
    }
}

async fn non_fungible_ids(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value =
        match parse_body::<shapes::StateEntityNonFungibleIdsPageRequest>(&body, &api.network) {
            Ok(value) => value,
            Err(refusal) => return refusal,
        };
    let ((owner, _), (resource, _)) = match parse_owner_and_nf_resource(&value, &api) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let (vault, vault_address) = match parse_address(&value, VAULT_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    if !matches!(
        vault.entity_type(),
        Some(EntityType::InternalNonFungibleVault | EntityType::InternalFungibleVault)
    ) {
        return invalid_entity(&vault_address);
    }
    let limit = match parse_limit(&value) {
        Ok(limit) => limit,
        Err(refusal) => return refusal,
    };
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        // The Gateway reads the vault's ids whoever holds it, whatever `address` and
        // `resource_address` say (it echoes them): read the entity that holds it.
        let holder = match holder(&api.store, &vault) {
            Ok(holder) => holder.unwrap_or(owner),
            Err(_) => return internal("the index does not read"),
        };
        let (state, rows) = match read_entity(
            &api,
            (&holder, &[]),
            at_version,
            (EntityType::InternalNonFungibleVault, true),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let enc = AddressBech32Encoder::new(&api.network);
        match ids_page(
            &api.store,
            &rows,
            &enc,
            state,
            (&owner, &resource, &vault),
            (cursor.as_deref(), limit),
        ) {
            Ok(page) => (StatusCode::OK, axum::Json(page)).into_response(),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}

async fn fungible_vaults(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityFungibleResourceVaultsPageRequest>(
        &body,
        &api.network,
    ) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (owner, address) = match parse_address(&value, ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let (resource, resource_address) = match parse_address(&value, RESOURCE_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    // The Gateway looks the resource up as a fungible resource and refuses any other entity.
    if resource.entity_type() != Some(EntityType::GlobalFungibleResourceManager) {
        return invalid_entity(&resource_address);
    }
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let (state, rows) = match read_entity(
            &api,
            (
                &owner,
                &[(&owner, &address), (&resource, &resource_address)],
            ),
            at_version,
            (EntityType::InternalFungibleVault, false),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let enc = AddressBech32Encoder::new(&api.network);
        match vaults_page_from_rows(rows, &enc, state, (&owner, &resource), cursor.as_deref()) {
            Ok(page) => (StatusCode::OK, axum::Json(page)).into_response(),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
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
#[path = "http_tests.rs"]
mod tests;
