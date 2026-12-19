//! `/state/entity/page/metadata`'s handler: its request checked as the Gateway's validator
//! checks it (`StateEntityMetadataPageRequestValidator`), then read with [`crate::metadata`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use radix_common::address::AddressBech32Encoder;

use super::kv::state_for_entities;
use crate::http::ApiState;
use crate::http::entity_routes::parse_limit;
use crate::http::errors::{entity_not_found, internal};
use crate::http::parse::{ADDRESS, parse_address, parse_body, parse_paging, resolve_at};
use crate::http::reads::{Answer, blocking};
use crate::metadata::{Lookup, lookup, metadata_page, pre_allocated_page};
use crate::model::EntityMetadataPageResponse;
use crate::shapes;

/// An entity's metadata, newest first sighting first, a page at a time.
pub(super) async fn metadata(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateEntityMetadataPageRequest>(&body, &api.network)?;
    let (entity, address) = parse_address(&value, ADDRESS, &api.network)?;
    let limit = parse_limit(&value);
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let state = state_for_entities(&api, at_version, &[(&entity, &address)])?;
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
                None => {
                    return Err(internal(
                        "the pre-allocated entity's metadata does not encode",
                    ));
                }
            },
            Ok(Lookup::NotFound) => return Err(entity_not_found(&address)),
            Err(_) => return Err(internal("the index does not read")),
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
                Ok((StatusCode::OK, axum::Json(page)).into_response())
            }
            Err(_) => Err(internal("the index does not read")),
        }
    })
    .await
}
