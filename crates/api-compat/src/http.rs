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
use radix_common::types::NodeId;
use radixd_index_store::Store;
use serde::Serialize;
use serde_json::Value;

use crate::fungibles::{
    FungiblesError, FungiblesRequest, entity_rows, page_from_rows, unchanged_since,
};
use crate::ledger::{ledger_state, ledger_state_at};
use crate::model::LedgerState;

/// What the routes read.
#[derive(Debug)]
pub struct ApiState {
    pub store: Arc<Store>,
    pub network: NetworkDefinition,
}

/// The routes this adapter serves.
pub fn router(state: Arc<ApiState>) -> Router {
    Router::new()
        .route("/state/entity/page/fungibles", post(fungibles))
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

/// The parts of a fungibles request this route reads, checked.
struct Parsed {
    owner: NodeId,
    address: String,
    per_vault: bool,
    cursor: Option<String>,
    at_version: Option<u64>,
}

fn parse_fungibles(body: &[u8], network: &NetworkDefinition) -> Result<Parsed, Response> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|e| invalid(one("", format!("The body is not JSON: {e}"))))?;
    let Some(address) = value.get("address") else {
        return Err(invalid(one(
            "address",
            "Required property 'address' not found in JSON.",
        )));
    };
    let bad_address = || {
        invalid(one(
            "Address",
            "'Address' must be a valid Bech32M-encoded RadixAddress.",
        ))
    };
    let address = address.as_str().ok_or_else(bad_address)?;
    let (_, bytes) = AddressBech32Decoder::new(network)
        .validate_and_decode(address)
        .map_err(|_| bad_address())?;
    let owner = NodeId(bytes.try_into().map_err(|_| bad_address())?);
    let per_vault = match value.get("aggregation_level") {
        None | Some(Value::Null) => false,
        Some(Value::String(level)) if level == "Global" => false,
        Some(Value::String(level)) if level == "Vault" => true,
        Some(other) => {
            return Err(invalid(one(
                "aggregation_level",
                format!("requested value {other} was not found"),
            )));
        }
    };
    let cursor = match value.get("cursor") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) => Some(c.clone()),
        Some(_) => {
            return Err(invalid(one(
                "Cursor",
                "'Cursor' must be Base64-encoded value.",
            )));
        }
    };
    let at_version = value
        .get("at_ledger_state")
        .and_then(|s| s.get("state_version"))
        .and_then(Value::as_u64);
    if cursor.is_some() && at_version.is_none() {
        return Err(invalid(one(
            "AtLedgerState",
            "AtLedgerState.StateVersion is required if cursor is provided",
        )));
    }
    Ok(Parsed {
        owner,
        address: address.to_owned(),
        per_vault,
        cursor,
        at_version,
    })
}

async fn fungibles(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let parsed = match parse_fungibles(&body, &api.network) {
        Ok(p) => p,
        Err(refusal) => return refusal,
    };
    let read = tokio::task::spawn_blocking(move || answer_fungibles(&api, &parsed)).await;
    match read {
        Ok(response) => response,
        Err(_) => internal("the read stopped"),
    }
}

fn answer_fungibles(api: &ApiState, parsed: &Parsed) -> Response {
    let network = &api.network.logical_name;
    let current = match ledger_state(&api.store, network) {
        Ok(Some(state)) => state,
        Ok(None) => return not_synced(),
        Err(_) => return internal("the ledger state does not read"),
    };
    let rows = match entity_rows(&api.store, &parsed.owner) {
        Ok(rows) => rows,
        Err(_) => return internal("the index does not read"),
    };
    // An earlier version is answered when the entity is as it was then: the answer is the
    // current one, with that version's ledger state.
    let state = match parsed.at_version {
        None => current,
        Some(at) if at == current.state_version => current,
        Some(at) => {
            let then = match ledger_state_at(&api.store, network, at) {
                Ok(then) => then,
                Err(_) => return internal("the ledger state does not read"),
            };
            let unchanged = match unchanged_since(&api.store, &parsed.owner, &rows, at) {
                Ok(unchanged) => unchanged,
                Err(_) => return internal("the index does not read"),
            };
            match then {
                Some(then) if unchanged => then,
                _ => return invalid(one("AtLedgerState", not_readable(at, &current))),
            }
        }
    };
    let request = FungiblesRequest {
        owner: parsed.owner,
        address: &parsed.address,
        per_vault: parsed.per_vault,
        cursor: parsed.cursor.as_deref(),
    };
    let enc = AddressBech32Encoder::new(&api.network);
    match page_from_rows(rows, &enc, state, &request) {
        Ok(page) => (StatusCode::OK, axum::Json(page)).into_response(),
        Err(FungiblesError::BadCursor) => {
            invalid(one("Cursor", "'Cursor' must be Base64-encoded value."))
        }
        Err(_) => internal("the index does not read"),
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
