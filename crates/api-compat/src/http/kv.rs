//! The key-value store routes' handlers: their requests checked as the Gateway's validators
//! check them (`StateKeyValueStoreKeysRequestValidator`, `StateKeyValueStoreDataRequestValidator`),
//! then read with [`crate::kv`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radix_common::types::{EntityType, NodeId};
use serde_json::Value;

use crate::at_ledger::At;
use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::entity_routes::parse_limit;
use crate::http::errors::{entity_not_found, unread};
use crate::http::parse::{AddressField, parse_at_version, parse_body, parse_paging, parse_typed};
use crate::http::reads::{Answer, blocking, ok_page};
use crate::kv::{keys_page, kv_known, read_entries};
use crate::model::{KeyValueStoreDataResponse, KeyValueStoreKeysResponse, LedgerState};
use crate::shapes;

const KV_ADDRESS: AddressField = (
    "key_value_store_address",
    "KeyValueStoreAddress",
    "Key Value Store Address",
);

/// The ledger state to answer at, once the index is known to hold the store: refused else as
/// the Gateway refuses an unknown entity.
fn state_with(
    api: &ApiState,
    at: Option<At>,
    kv: &NodeId,
    address: &str,
) -> Result<LedgerState, Response> {
    let state = pinned(api, at, &[])?.state;
    match kv_known(&api.store, kv).map_err(unread)? {
        true => Ok(state),
        false => Err(entity_not_found(address)),
    }
}

/// `keys`, as the request validation (see [`shapes`]) let them through: 1 to 100 items, each
/// with `key_hex` (hex of whole bytes) or `key_json` (programmatic JSON as the Gateway's SDK
/// reads it, encoded to SBOR as its toolkit does). As at the Gateway, a `key_json` the toolkit
/// cannot encode is left out, unreported.
fn parse_keys(value: &Value) -> Vec<Vec<u8>> {
    let given = |item: &Value, field: &str| item.get(field).filter(|v| !v.is_null()).cloned();
    value
        .get("keys")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(
            |item| match (given(item, "key_hex"), given(item, "key_json")) {
                (Some(Value::String(text)), _) => hex::decode(text).ok(),
                (None, Some(model)) => crate::sbor_json::encode_programmatic(&model),
                _ => None,
            },
        )
        .collect()
}

/// A key-value store's keys, newest first sighting first, a page at a time.
pub(super) async fn kv_keys(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateKeyValueStoreKeysRequest>(&body, &api.network)?;
    let (kv, address) = parse_typed(&value, KV_ADDRESS, EntityType::InternalKeyValueStore, &api)?;
    let limit = parse_limit(&value);
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let state = state_with(&api, at_version, &kv, &address)?;
        let enc = api.encoder();
        let (total_count, items, next_cursor) = keys_page(
            &api.store,
            &enc,
            &kv,
            state.state_version,
            (cursor.as_deref(), limit),
        )
        .map_err(unread)?;
        let page = KeyValueStoreKeysResponse {
            ledger_state: state,
            key_value_store_address: address,
            total_count,
            next_cursor,
            items,
        };
        ok_page(page)
    })
    .await
}

/// The asked keys' entries in a key-value store.
pub(super) async fn kv_data(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateKeyValueStoreDataRequest>(&body, &api.network)?;
    let (kv, address) = parse_typed(&value, KV_ADDRESS, EntityType::InternalKeyValueStore, &api)?;
    let keys = parse_keys(&value);
    let at_version = parse_at_version(&value)?;
    blocking(move || -> Answer {
        let state = state_with(&api, at_version, &kv, &address)?;
        let enc = api.encoder();
        let entries =
            read_entries(&api.store, &enc, &kv, &keys, state.state_version).map_err(unread)?;
        let page = KeyValueStoreDataResponse {
            ledger_state: state,
            key_value_store_address: address,
            entries,
        };
        ok_page(page)
    })
    .await
}
