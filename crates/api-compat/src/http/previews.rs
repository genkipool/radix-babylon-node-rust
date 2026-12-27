//! The transaction previews: the request checked as the Gateway checks it, asked of this
//! machine's node over its Core API, and the node's answer given in the Gateway's form
//! (`TransactionPreviewService`). Nothing is sent to the network.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use serde_json::{Map, Value, json};

use crate::cost::{Busy, Work, turn_at};
use crate::http::ApiState;
use crate::http::errors::{failed, other_error};
use crate::http::node::{NotAsked, asked, does_not_read, message_in, refused};
use crate::http::parse::parse_body;
use crate::http::reads::{Answer, ok_page};
use crate::shapes;
use crate::turns::Turns;

/// The largest body: a transaction is 1 MiB at most, twice that in hex, with room for the rest.
pub(super) const MAX_BODY: usize = 4 * 1024 * 1024;

/// How many previews the node runs at once for this API; more wait, holding no thread. A
/// preview runs the engine, so it costs the node far more than a read.
pub(crate) const AT_ONCE: usize = 4;
/// The longest answer waited for: the Gateway's client gives up sooner or at the same time.
const WITHIN: Duration = Duration::from_secs(10);
static PREVIEWS: Turns = Turns::new(AT_ONCE, Work::Previews);

/// The bytes of a request past which it is long: the node takes some 4 ms for each KiB of its
/// manifest, and one of some dozens of instructions is under this.
const LONG: usize = 8 << 10;
/// Long previews have all the turns but one, so that one that is not waits for no long one to end.
static LONG_PREVIEWS: Turns = Turns::new(AT_ONCE - 1, Work::Previews);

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
/// request, of `bytes`, is the client's error, in the node's words.
async fn ask(
    api: Arc<ApiState>,
    path: &'static str,
    (request, bytes): (Value, usize),
    form: fn(Map<String, Value>) -> Value,
) -> Answer {
    let not_given = |why: String| failed("the node did not give the preview", why);
    let long = if bytes > LONG {
        let turn = turn_at(&LONG_PREVIEWS, Work::Previews.expected(bytes)).await;
        Some(turn.map_err(|Busy| crate::public::busy())?)
    } else {
        None
    };
    // Kept until the node ends, also when the client is gone before.
    let ended = move |answer| {
        drop(long);
        answer
    };
    let answer = asked(&api, &PREVIEWS, (path, request), WITHIN, ended).await;
    let answer = answer.and_then(|said| said.map_err(NotAsked::Failed));
    let (status, body) = answer.map_err(|why| why.answer("the node did not give the preview"))?;
    if status == 200 {
        return match serde_json::from_slice(&body) {
            Ok(said) => ok_page(form(said)),
            Err(why) => Err(not_given(does_not_read(why))),
        };
    }
    match (status, message_in(&body)) {
        (400..=499, Some(why)) => Err(other_error(why)),
        _ => Err(not_given(refused(status, &body))),
    }
}

/// `/transaction/preview`.
pub(super) async fn preview(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::TransactionPreviewRequest>(&body, &api.network)?;
    let request = core_request(&api.network.logical_name, &request)?;
    let request = (request, body.len());
    ask(api, "/core/transaction/preview", request, gateway_answer).await
}

/// `/transaction/preview-v2`.
pub(super) async fn preview_v2(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::TransactionPreviewV2Request>(&body, &api.network)?;
    let request = core_request_v2(&api.network.logical_name, &request);
    ask(
        api,
        "/core/transaction/preview-v2",
        (request, body.len()),
        gateway_answer_v2,
    )
    .await
}
