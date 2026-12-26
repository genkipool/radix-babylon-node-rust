//! The Gateway-shaped error answers: invalid requests, not synced, missing or refused entities.

use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::http::{ErrorBody, ErrorDetails, ValidationError};

/// Distinct per answer, in the W3C trace-context shape the Gateway uses.
pub(crate) fn trace_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("00-{started:032x}-{n:016x}-00")
}

pub(super) fn invalid(errors: Vec<ValidationError>) -> Response {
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
pub(super) fn other_error(text: String) -> Response {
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

/// The Gateway's `InvalidTransactionException`: a transaction that cannot be committed. The
/// mainnet Gateway repeats the message as the `type`, against its own API's definition; radixd
/// gives the type the definition names.
pub(super) fn invalid_transaction(why: String) -> Response {
    let body = serde_json::json!({
        "message": why,
        "code": 400,
        "details": {"type": "InvalidTransactionError"},
        "trace_id": trace_id(),
    });
    (StatusCode::BAD_REQUEST, axum::Json(body)).into_response()
}

pub(super) fn one(path: &str, error: impl Into<String>) -> Vec<ValidationError> {
    vec![ValidationError {
        path: path.into(),
        errors: vec![error.into()],
    }]
}

/// The API's own failure, with nothing more known than `what`.
pub(super) fn internal(what: &'static str) -> Response {
    broken(what, None)
}

/// The API's own failure and the error behind it: the operator is told both, the client `what`.
pub(super) fn failed<E: Debug>(what: &'static str, cause: E) -> Response {
    broken(what, Some(&cause))
}

fn broken(what: &'static str, cause: Option<&dyn Debug>) -> Response {
    let trace_id = trace_id();
    crate::faults::record(what, cause, &trace_id);
    let body = ErrorBody {
        message: format!("Internal server error: {what}"),
        code: 500,
        details: ErrorDetails {
            kind: "InternalServerError",
            validation_errors: Vec::new(),
        },
        trace_id,
    };
    (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(body)).into_response()
}

/// A read of the index that failed, whatever it failed on.
pub(super) fn unread<E: Debug>(cause: E) -> Response {
    failed("the index does not read", cause)
}

pub(super) fn not_synced() -> Response {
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
pub(super) fn null_result() -> Response {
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

pub(super) fn invalid_entity(address: &str) -> Response {
    entity_refusal(
        StatusCode::BAD_REQUEST,
        "Invalid entity",
        "InvalidEntityError",
        address,
    )
}

/// The Gateway's refusal of an address it holds no entity for.
pub(super) fn entity_not_found(address: &str) -> Response {
    entity_refusal(
        StatusCode::NOT_FOUND,
        "Entity not found",
        "EntityNotFoundError",
        address,
    )
}

/// The Gateway's `TransactionNotFoundException`.
pub(super) fn transaction_not_found(intent_hash: &str) -> Response {
    let body = serde_json::json!({
        "message": "Transaction not found",
        "code": 404,
        "details": {"type": "TransactionNotFoundError", "intent_hash": intent_hash},
        "trace_id": trace_id(),
    });
    (StatusCode::NOT_FOUND, axum::Json(body)).into_response()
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
