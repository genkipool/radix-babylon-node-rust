//! The key-value store routes' handlers: their requests checked as the Gateway's validators
//! check them (`StateKeyValueStoreKeysRequestValidator`, `StateKeyValueStoreDataRequestValidator`),
//! then read with [`crate::kv`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::AddressBech32Encoder;
use radix_common::types::{EntityType, NodeId};
use serde_json::Value;

use super::{
    AddressField, ApiState, PAGE_SIZE, ValidationError, blocking, check_lag, entity_not_found,
    internal, invalid, invalid_entity, ledger_state, ledger_state_at, not_readable, not_synced,
    one, parse_address, parse_at_version, parse_body, parse_limit, parse_paging, resolve_at,
};
use crate::kv::{KvError, keys_page, kv_known, read_entries};
use crate::metadata::{Lookup, lookup};
use crate::model::{KeyValueStoreDataResponse, KeyValueStoreKeysResponse, LedgerState};
use crate::shapes;

const KV_ADDRESS: AddressField = (
    "key_value_store_address",
    "KeyValueStoreAddress",
    "Key Value Store Address",
);

/// The ledger state to answer at: the top (if the index is not too far behind) or an earlier
/// version the index holds a ledger state for.
pub(super) fn state_for(api: &ApiState, at_version: Option<u64>) -> Result<LedgerState, Response> {
    let network = &api.network.logical_name;
    let current = match ledger_state(&api.store, network) {
        Ok(Some(state)) => state,
        Ok(None) => return Err(not_synced()),
        Err(_) => return Err(internal("the ledger state does not read")),
    };
    match at_version {
        None => {
            check_lag(api, "Read")?;
            Ok(current)
        }
        Some(at) if at == current.state_version => Ok(current),
        Some(at) => match ledger_state_at(&api.store, network, at) {
            Ok(Some(then)) => Ok(then),
            Ok(None) => Err(invalid(one("AtLedgerState", not_readable(at, &current)))),
            Err(_) => Err(internal("the ledger state does not read")),
        },
    }
}

/// For a refused earlier version (see [`state_for`]; `at_version` as [`resolve_at`] gives it,
/// so never beyond the index): the Gateway's "Entity not found" when the entity did not exist
/// yet at that version, which needs no ledger state of then; `None` keeps the refusal.
pub(super) fn not_yet_created(
    api: &ApiState,
    entity: &NodeId,
    address: &str,
    at_version: Option<u64>,
) -> Option<Response> {
    match lookup(&api.store, entity, at_version?) {
        Ok(Lookup::NotFound) => Some(entity_not_found(address)),
        Ok(Lookup::Exists | Lookup::PreAllocated) | Err(_) => None,
    }
}

/// [`state_for`], except that a refused earlier version answers the Gateway's "Entity not found"
/// for the first of `entities` (in the order the Gateway looks them up) that did not exist yet
/// then (see [`not_yet_created`]).
pub(super) fn state_for_entities(
    api: &ApiState,
    at_version: Option<u64>,
    entities: &[(&NodeId, &str)],
) -> Result<LedgerState, Response> {
    state_for(api, at_version)
        .map_err(|refusal| first_not_yet_created(api, entities, at_version).unwrap_or(refusal))
}

/// The first of `entities` that did not exist yet at `at_version`, as [`not_yet_created`] tells.
pub(super) fn first_not_yet_created(
    api: &ApiState,
    entities: &[(&NodeId, &str)],
    at_version: Option<u64>,
) -> Option<Response> {
    entities
        .iter()
        .find_map(|(entity, address)| not_yet_created(api, entity, address, at_version))
}

/// The store's address, refused unless it names a key-value store.
fn parse_store(value: &Value, api: &ApiState) -> Result<(NodeId, String), Response> {
    let (kv, address) = parse_address(value, KV_ADDRESS, &api.network)?;
    if kv.entity_type() != Some(EntityType::InternalKeyValueStore) {
        return Err(invalid_entity(&address));
    }
    Ok((kv, address))
}

/// Whether the index holds the store: refused as the Gateway refuses an unknown entity.
fn check_known(api: &ApiState, kv: &NodeId, address: &str) -> Result<(), Response> {
    match kv_known(&api.store, kv) {
        Ok(true) => Ok(()),
        Ok(false) => Err(entity_not_found(address)),
        Err(_) => Err(internal("the index does not read")),
    }
}

/// `keys`: 1 to 100 items, each with `key_hex` (hex of whole bytes) or `key_json` (programmatic
/// JSON as the Gateway's SDK reads it, encoded to SBOR as its toolkit does).
fn parse_keys(value: &Value) -> Result<Vec<Vec<u8>>, Response> {
    let empty = || invalid(one("Keys", "'Keys' must not be empty."));
    let keys = match value.get("keys") {
        None | Some(Value::Null) => return Err(empty()),
        Some(Value::Array(keys)) if keys.is_empty() => return Err(empty()),
        Some(Value::Array(keys)) => keys,
        // The shape check lets only arrays and null through.
        Some(_) => return Err(empty()),
    };
    if keys.len() > PAGE_SIZE {
        return Err(invalid(one(
            "Keys.Count",
            format!("'Keys Count' must be less than or equal to '{PAGE_SIZE}'."),
        )));
    }
    let mut out = Vec::with_capacity(keys.len());
    for (i, item) in keys.iter().enumerate() {
        let given = |field: &str| item.get(field).filter(|v| !v.is_null());
        let at = |path: &str, message: &str| {
            invalid(vec![ValidationError {
                path: format!("Keys[{i}]{path}"),
                errors: vec![message.to_owned()],
            }])
        };
        if item.is_null() {
            return Err(at("", "'Keys' must not be empty."));
        }
        match (given("key_hex").and_then(Value::as_str), given("key_json")) {
            (Some(text), _) => match hex::decode(text) {
                Ok(bytes) => out.push(bytes),
                Err(_) => return Err(at(".KeyHex", "'Key Hex' must be HEX-encoded value.")),
            },
            // As the Gateway: a `key_json` the toolkit cannot encode is left out, unreported.
            (None, Some(model)) => out.extend(crate::sbor_json::encode_programmatic(model)),
            (None, None) => {
                return Err(at("", "Either key_hex or key_json must be not empty."));
            }
        }
    }
    Ok(out)
}

/// A key-value store's keys, newest first sighting first, a page at a time.
pub(super) async fn kv_keys(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateKeyValueStoreKeysRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (kv, address) = match parse_store(&value, &api) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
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
        let state = match state_for(&api, at_version) {
            Ok(state) => state,
            Err(refusal) => return refusal,
        };
        if let Err(refusal) = check_known(&api, &kv, &address) {
            return refusal;
        }
        let enc = AddressBech32Encoder::new(&api.network);
        match keys_page(
            &api.store,
            &enc,
            &kv,
            state.state_version,
            (cursor.as_deref(), limit),
        ) {
            Ok((total_count, items, next_cursor)) => {
                let page = KeyValueStoreKeysResponse {
                    ledger_state: state,
                    key_value_store_address: address,
                    total_count,
                    next_cursor,
                    items,
                };
                (StatusCode::OK, axum::Json(page)).into_response()
            }
            Err(KvError::Data(_)) => internal("the index does not read"),
        }
    })
    .await
}

/// The asked keys' entries in a key-value store.
pub(super) async fn kv_data(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateKeyValueStoreDataRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (kv, address) = match parse_store(&value, &api) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let keys = match parse_keys(&value) {
        Ok(keys) => keys,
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
        let state = match state_for(&api, at_version) {
            Ok(state) => state,
            Err(refusal) => return refusal,
        };
        if let Err(refusal) = check_known(&api, &kv, &address) {
            return refusal;
        }
        let enc = AddressBech32Encoder::new(&api.network);
        match read_entries(&api.store, &enc, &kv, &keys, state.state_version) {
            Ok(entries) => {
                let answer = KeyValueStoreDataResponse {
                    ledger_state: state,
                    key_value_store_address: address,
                    entries,
                };
                (StatusCode::OK, axum::Json(answer)).into_response()
            }
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}
