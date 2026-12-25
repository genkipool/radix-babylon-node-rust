//! `/state/entity/page/metadata`'s handler: its request checked as the Gateway's validator
//! checks it (`StateEntityMetadataPageRequestValidator`), then read with [`crate::metadata`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;

use super::at_state::pinned;
use crate::http::ApiState;
use crate::http::entity_routes::parse_limit;
use crate::http::errors::{entity_not_found, internal, unread};
use crate::http::parse::{ADDRESS, parse_address, parse_body, parse_paging};
use crate::http::reads::{Answer, blocking, ok_page};
use crate::kv::DEFINITIONS_READ_LIMIT;
use crate::metadata::{Lookup, lookup, metadata_page, pre_allocated_page};
use crate::model::EntityMetadataPageResponse;
use crate::shapes;

/// An entity's metadata, newest first sighting first, a page at a time.
pub(super) async fn metadata(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateEntityMetadataPageRequest>(&body, &api.network)?;
    let (entity, address) = parse_address(&value, ADDRESS, &api.network)?;
    let limit = parse_limit(&value);
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(api, move |api| -> Answer {
        let state = pinned(api, at_version, &[(&entity, &address)])?.state;
        let enc = api.encoder();
        let page = match lookup(&api.store, &entity, state.state_version) {
            Ok(Lookup::Exists) => metadata_page(
                &api.store,
                &enc,
                &entity,
                state.state_version,
                (cursor.as_deref(), limit),
                DEFINITIONS_READ_LIMIT,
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
            Err(e) => return Err(unread(e)),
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
                ok_page(page)
            }
            Err(e) => Err(unread(e)),
        }
    })
    .await
}
