//! The transaction previews: the request checked as the Gateway checks it, asked of this
//! machine's node over its Core API, and the node's answer given in the Gateway's form
//! (`TransactionPreviewService`). Nothing is sent to the network.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use serde_json::{Map, Value, json};
use tokio::sync::Semaphore;

use crate::http::ApiState;
use crate::http::errors::{internal, other_error};
use crate::http::parse::parse_body;
use crate::http::reads::{Answer, ok_page};
use crate::shapes;

/// The largest body: a transaction is 1 MiB at most, twice that in hex, with room for the rest.
pub(super) const MAX_BODY: usize = 4 * 1024 * 1024;

/// How many previews the node runs at once for this API; more wait, holding no thread. A
/// preview runs the engine, so it costs the node far more than a read.
const AT_ONCE: usize = 4;
static PREVIEWS: Semaphore = Semaphore::const_new(AT_ONCE);

/// This machine's node, asked over its Core API.
pub trait CoreApi: std::fmt::Debug + Send + Sync {
    /// The status and body the node answers a POST of `body` to `path` with; `None` when it does
    /// not answer.
    fn post(&self, path: &str, body: &[u8]) -> Option<(u16, Vec<u8>)>;
}

fn flag(of: Option<&Value>, name: &str) -> bool {
    of.and_then(|o| o.get(name)).and_then(Value::as_bool) == Some(true)
}

/// The request's `flags`, every one given.
fn preview_flags(request: &Value) -> Value {
    let flag = |name| flag(request.get("flags"), name);
    json!({
        "use_free_credit": flag("use_free_credit"),
        "assume_all_signature_proofs": flag("assume_all_signature_proofs"),
        "skip_epoch_check": flag("skip_epoch_check"),
        "disable_auth_checks": flag("disable_auth_checks"),
    })
}

/// `message` as the Gateway passes it on: an object of a type it knows, nothing when it is not
/// an object, and refused when it is another.
fn message(request: &Value) -> Result<Option<&Value>, Response> {
    let Some(message) = request.get("message").filter(|m| m.is_object()) else {
        return Ok(None);
    };
    match message.get("type").and_then(Value::as_str) {
        Some("Plaintext" | "Encrypted") => Ok(Some(message)),
        _ => Err(other_error("Unable to parse TX message".into())),
    }
}

fn core_request(network: &str, request: &Value) -> Result<Value, Response> {
    let number = |name: &str| request.get(name).and_then(Value::as_i64).unwrap_or(0);
    let mut out = json!({
        "network": network,
        "manifest": request["manifest"],
        "start_epoch_inclusive": number("start_epoch_inclusive"),
        "end_epoch_exclusive": number("end_epoch_exclusive"),
        "notary_is_signatory": flag(Some(request), "notary_is_signatory"),
        "tip_percentage": number("tip_percentage"),
        "nonce": number("nonce"),
        "signer_public_keys": request["signer_public_keys"],
        "flags": preview_flags(request),
        "options": {
            "radix_engine_toolkit_receipt":
                flag(request.get("opt_ins"), "radix_engine_toolkit_receipt"),
        },
    });
    for name in ["blobs_hex", "notary_public_key"] {
        if let Some(value) = request.get(name) {
            out[name] = value.clone();
        }
    }
    if let Some(message) = message(request)? {
        out["message"] = message.clone();
    }
    Ok(out)
}

fn core_request_v2(network: &str, request: &Value) -> Value {
    let opt_in = |name| flag(request.get("opt_ins"), name);
    json!({
        "network": network,
        "preview_transaction": request["preview_transaction"],
        "flags": preview_flags(request),
        "options": {
            "core_api_receipt": opt_in("core_api_receipt"),
            "radix_engine_toolkit_receipt": opt_in("radix_engine_toolkit_receipt"),
            "logs": opt_in("logs"),
        },
    })
}

/// The members `(from the node, in the answer)` that the node gave.
fn renamed(mut from: Map<String, Value>, members: &[(&str, &str)]) -> Value {
    members
        .iter()
        .filter_map(|(theirs, ours)| Some(((*ours).to_owned(), from.remove(*theirs)?)))
        .filter(|(_, value)| !value.is_null())
        .collect()
}

fn gateway_answer(core: Map<String, Value>) -> Value {
    renamed(
        core,
        &[
            ("encoded_receipt", "encoded_receipt"),
            (
                "radix_engine_toolkit_receipt",
                "radix_engine_toolkit_receipt",
            ),
            ("receipt", "receipt"),
            ("instruction_resource_changes", "resource_changes"),
            ("logs", "logs"),
        ],
    )
}

fn gateway_answer_v2(mut core: Map<String, Value>) -> Value {
    let version = core
        .get_mut("at_ledger_state")
        .and_then(|at| at.get_mut("state_version"))
        .map(Value::take);
    if let Some(version) = version {
        core.insert("version".into(), version);
    }
    renamed(
        core,
        &[
            ("version", "at_ledger_state_version"),
            (
                "radix_engine_toolkit_receipt",
                "radix_engine_toolkit_receipt",
            ),
            ("receipt", "receipt"),
            ("logs", "logs"),
        ],
    )
}

/// Asks the node and gives its answer through `form`. What the node says is wrong with the
/// request is the client's error, in the node's words.
async fn ask(
    api: Arc<ApiState>,
    path: &'static str,
    request: Value,
    form: fn(Map<String, Value>) -> Value,
) -> Answer {
    let silent = || internal("the node did not answer the preview");
    let node = api.node.clone().ok_or_else(silent)?;
    let _turn = PREVIEWS.acquire().await.map_err(|_| silent())?;
    let body = request.to_string();
    let answer = tokio::task::spawn_blocking(move || node.post(path, body.as_bytes()));
    let (status, body) = answer.await.ok().flatten().ok_or_else(silent)?;
    let Ok(Value::Object(said)) = serde_json::from_slice(&body) else {
        return Err(silent());
    };
    match status {
        200 => ok_page(form(said)),
        400..=499 => match said.get("message").and_then(Value::as_str) {
            Some(why) => Err(other_error(why.to_owned())),
            None => Err(silent()),
        },
        _ => Err(silent()),
    }
}

/// `/transaction/preview`.
pub(super) async fn preview(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::TransactionPreviewRequest>(&body, &api.network)?;
    let request = core_request(&api.network.logical_name, &request)?;
    ask(api, "/core/transaction/preview", request, gateway_answer).await
}

/// `/transaction/preview-v2`.
pub(super) async fn preview_v2(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::TransactionPreviewV2Request>(&body, &api.network)?;
    let request = core_request_v2(&api.network.logical_name, &request);
    ask(
        api,
        "/core/transaction/preview-v2",
        request,
        gateway_answer_v2,
    )
    .await
}
