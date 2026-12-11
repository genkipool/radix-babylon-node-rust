//! `/state/entity/page/metadata`'s handler: its request checked as the Gateway's validator
//! checks it (`StateEntityMetadataPageRequestValidator`), then read with [`crate::metadata`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::AddressBech32Encoder;

use super::kv::state_for_entities;
use super::{
    ADDRESS, ApiState, blocking, entity_not_found, internal, parse_address, parse_body,
    parse_limit, parse_paging, resolve_at,
};
use crate::kv::KvError;
use crate::metadata::{Lookup, lookup, metadata_page, pre_allocated_page};
use crate::model::EntityMetadataPageResponse;
use crate::shapes;

/// An entity's metadata, newest first sighting first, a page at a time.
pub(super) async fn metadata(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityMetadataPageRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (entity, address) = match parse_address(&value, ADDRESS, &api.network) {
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
        let state = match state_for_entities(&api, at_version, &[(&entity, &address)]) {
            Ok(state) => state,
            Err(refusal) => return refusal,
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let page = match lookup(&api.store, &entity, state.state_version) {
            Ok(Lookup::Exists) => metadata_page(
                &api.store,
                &enc,
                &entity,
                state.state_version,
                (cursor.as_deref(), limit),
            ),
            Ok(Lookup::PreAllocated) => match pre_allocated_page(&entity, &enc) {
                Some(page) => Ok(page),
                None => return internal("the pre-allocated entity's metadata does not encode"),
            },
            Ok(Lookup::NotFound) => return entity_not_found(&address),
            Err(_) => return internal("the index does not read"),
        };
        match page {
            Ok((total_count, items, next_cursor)) => {
                let page = EntityMetadataPageResponse {
                    ledger_state: state,
                    total_count,
                    next_cursor,
                    items,
                    address,
                };
                (StatusCode::OK, axum::Json(page)).into_response()
            }
            Err(KvError::Data(_)) => internal("the index does not read"),
        }
    })
    .await
}
