//! Index reads off the async threads, pinned to a ledger state, with paging cursors.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::types::{EntityType, NodeId};
use serde::Serialize;
use serde_json::Value;

use crate::fungibles::{VaultRow, unchanged_since, vault_rows, vault_rows_at};
use crate::http::details;
use crate::http::errors::{internal, invalid, not_synced, one};
use crate::http::kv::first_not_yet_created;
use crate::http::{ApiState, check_lag, not_readable};
use crate::ledger::{ledger_state, ledger_state_at};
use crate::model::LedgerState;

/// The ledger state to answer at, with the entity's vaults; an earlier version only while the
/// entity is as it was then (the answer is then the current one with that version's state).
pub(super) fn read_entity(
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
pub(super) fn rows_at(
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

/// A page answered with each item's resource's `explicit_metadata` when keys are asked, as the
/// Gateway's `EntityStateQuerier` adds them (`MetadataMultiLookupQuery` at the page's version).
pub(super) fn page_with_metadata<P: Serialize>(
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

pub(super) fn bad_cursor() -> Response {
    invalid(one("Cursor", "'Cursor' must be Base64-encoded value."))
}

/// What a route answers: its page, or the refusal or failure that stopped it (axum writes
/// either one as it is).
pub(super) type Answer = Result<Response, Response>;

/// Runs a read off the async threads.
pub(super) async fn blocking<R: IntoResponse + Send + 'static>(
    read: impl FnOnce() -> R + Send + 'static,
) -> Answer {
    tokio::task::spawn_blocking(read)
        .await
        .map(IntoResponse::into_response)
        .map_err(|_| internal("the read stopped"))
}
