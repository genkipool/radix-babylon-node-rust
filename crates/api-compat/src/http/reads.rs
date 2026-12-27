//! Index reads off the async threads, pinned to a ledger state, with paging cursors.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::network::NetworkDefinition;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::View;
use serde::Serialize;
use serde_json::Value;

use crate::at_ledger::At;
use crate::cost::{Busy, Work, measured, read_turn};
use crate::fungibles::{VaultRow, unchanged_since, vault_rows, vault_rows_at};
use crate::http::at_state::{AskedEntities, Pinned, not_readable, pinned};
use crate::http::details;
use crate::http::errors::{failed, internal, invalid, one, unread};
use crate::http::{ApiState, NodeTip};
use crate::model::LedgerState;

/// What one request reads: the index as it was when the request began, however long it takes.
/// The follower commits while requests are read; without one view for all of a request's reads,
/// its rows could be of a later version than the ledger state it answers with.
pub(super) struct Reading<'a> {
    pub(super) store: View<'a>,
    pub(super) network: &'a NetworkDefinition,
    pub(super) max_lag: Option<Duration>,
    pub(super) now_ms: fn() -> i64,
    pub(super) node_tip: Option<&'a NodeTip>,
}

impl<'a> Reading<'a> {
    pub(super) fn new(api: &'a ApiState) -> Self {
        Self {
            store: api.store.view(),
            network: &api.network,
            max_lag: api.max_lag,
            now_ms: api.now_ms,
            node_tip: api.node_tip.as_deref(),
        }
    }

    /// Writes addresses as the network's.
    pub(super) fn encoder(&self) -> AddressBech32Encoder {
        AddressBech32Encoder::new(self.network)
    }
}

/// The ledger state to answer at, with the entity's vaults; an earlier version only while the
/// entity is as it was then (the answer is then the current one with that version's state).
pub(super) fn read_entity(
    api: &Reading<'_>,
    (owner, asked): (&NodeId, AskedEntities<'_>),
    at_version: Option<At>,
    (kind, ids): (EntityType, bool),
) -> Result<(LedgerState, Vec<VaultRow>), Response> {
    let Pinned { state, current } = pinned(api, at_version, asked)?;
    let rows = rows_at(api, owner, (kind, ids), state.state_version, &current)?;
    Ok((state, rows))
}

/// The entity's vaults of `kind` at version `at` (`current` the index's top): the current rows
/// while the entity is as it was then; else their history (balances, and counts of ids); else
/// refused. `ids`: the answer lists non-fungible ids, which the history does not keep.
pub(super) fn rows_at(
    api: &Reading<'_>,
    owner: &NodeId,
    (kind, ids): (EntityType, bool),
    at: u64,
    current: &LedgerState,
) -> Result<Vec<VaultRow>, Response> {
    // The Gateway leaves an entity's royalty vault out of its resources.
    let royalty = crate::details_state::royalty_vault(&api.store, owner, current.state_version)
        .map_err(unread)?;
    let rows = rows_at_all(api, owner, (kind, ids), at, current)?;
    Ok(rows
        .into_iter()
        .filter(|row| Some(row.vault) != royalty)
        .collect())
}

fn rows_at_all(
    api: &Reading<'_>,
    owner: &NodeId,
    (kind, ids): (EntityType, bool),
    at: u64,
    current: &LedgerState,
) -> Result<Vec<VaultRow>, Response> {
    let rows = vault_rows(&api.store, owner, kind).map_err(unread)?;
    if at == current.state_version {
        return Ok(rows);
    }
    let refused = || not_readable(at);
    let unchanged = unchanged_since(&api.store, owner, &rows, at).map_err(unread)?;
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
        Err(e) => Err(unread(e)),
    }
}

/// A page answered with each item's resource's `explicit_metadata` when keys are asked, as the
/// Gateway's `EntityStateQuerier` adds them (`MetadataMultiLookupQuery` at the page's version).
pub(super) fn page_with_metadata<P: Serialize>(
    api: &Reading<'_>,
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
    let dec = AddressBech32Decoder::new(api.network);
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

/// A page, answered.
pub(super) fn ok_page(page: impl Serialize) -> Answer {
    Ok((StatusCode::OK, axum::Json(page)).into_response())
}

/// Runs a request's reads off the async threads, all of them over one view of the index, once it
/// is its client's turn.
pub(super) async fn read<R: Send + 'static>(
    api: &Arc<ApiState>,
    work: impl FnOnce(&Reading<'_>) -> Result<R, Response> + Send + 'static,
) -> Result<R, Response> {
    let turn = read_turn().await.map_err(|Busy| crate::public::busy())?;
    let api = Arc::clone(api);
    let work = measured(Work::Reads, move || work(&Reading::new(&api)));
    let read = tokio::task::spawn_blocking(move || {
        let read = work();
        drop(turn);
        read
    });
    read.await.map_err(|e| failed("the read stopped", e))?
}

/// [`read`], for a route that answers with what it read.
pub(super) async fn blocking<R: IntoResponse + Send + 'static>(
    api: Arc<ApiState>,
    work: impl FnOnce(&Reading<'_>) -> R + Send + 'static,
) -> Answer {
    read(&api, move |index| Ok(work(index).into_response())).await
}
