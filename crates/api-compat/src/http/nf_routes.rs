//! The non-fungible routes: locations, data and minted ids.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radix_common::types::{EntityType, NodeId};

use crate::at_ledger::At;
use crate::http::at_state::{Pinned, not_readable, pinned, refused};
use crate::http::entity_routes::parse_limit;
use crate::http::errors::{entity_not_found, unread};
use crate::http::parse::{
    RESOURCE_ADDRESS, parse_at_version, parse_body, parse_paging, parse_typed,
};
use crate::http::reads::{Answer, blocking, ok_page};
use crate::http::{ApiState, parse_ids};
use crate::location::locate;
use crate::minted::minted_page;
use crate::model::{
    NonFungibleDataResponse, NonFungibleIdsCollection, NonFungibleIdsResponse,
    NonFungibleLocationPage,
};
use crate::nf_data::{DataError, id_type, id_type_name, read_data};
use crate::shapes;

/// The kind of resource every route here asks about.
const NON_FUNGIBLE: EntityType = EntityType::GlobalNonFungibleResourceManager;

/// The resource (with its address), the ids and the version a request about ids names.
type AskedIds = ((NodeId, String), Vec<String>, Option<At>);

/// A request about ids of a non-fungible resource, checked as `T`.
fn parse_asked_ids<T: shapes::Shape>(body: &[u8], api: &ApiState) -> Result<AskedIds, Response> {
    let value = parse_body::<T>(body, &api.network)?;
    let resource = parse_typed(&value, RESOURCE_ADDRESS, NON_FUNGIBLE, api)?;
    Ok((resource, parse_ids(&value), parse_at_version(&value)?))
}

pub(super) async fn non_fungible_location(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let ((resource, resource_address), ids, at_version) =
        parse_asked_ids::<shapes::StateNonFungibleLocationRequest>(&body, &api)?;
    blocking(move || -> Answer {
        let asked = [(&resource, resource_address.as_str())];
        let Pinned { state, current } = pinned(&api, at_version, &asked)?;
        let enc = api.encoder();
        let items = locate(&api.store, &enc, &resource, &ids).map_err(unread)?;
        // Only the current location is kept: an earlier version is answered while no asked id
        // has moved since.
        let at = state.state_version;
        if items.iter().any(|i| i.last_updated_at_state_version > at) {
            return Err(refused(&api, &asked, at, &current));
        }
        let page = NonFungibleLocationPage {
            ledger_state: state,
            resource_address,
            non_fungible_ids: items,
        };
        ok_page(page)
    })
    .await
}

/// Each asked id's data at a version. Data writes are kept with their versions, so a version is
/// read as it was unless an asked id's state then is only known from later (seeded ids).
pub(super) async fn non_fungible_data(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let ((resource, resource_address), ids, at_version) =
        parse_asked_ids::<shapes::StateNonFungibleDataRequest>(&body, &api)?;
    blocking(move || -> Answer {
        let Pinned { state, current } =
            pinned(&api, at_version, &[(&resource, &resource_address)])?;
        let kind = match id_type(&api.store, &resource) {
            Ok(kind) => kind,
            Err(_) => return Err(entity_not_found(&resource_address)),
        };
        let enc = api.encoder();
        let items = match read_data(&api.store, &enc, &resource, &ids, state.state_version) {
            Ok(items) => items,
            Err(DataError::Unknowable) => {
                return Err(not_readable(state.state_version, &current));
            }
            Err(e) => return Err(unread(e)),
        };
        let page = NonFungibleDataResponse {
            ledger_state: state,
            resource_address,
            non_fungible_id_type: id_type_name(kind),
            non_fungible_ids: items,
        };
        ok_page(page)
    })
    .await
}

/// A resource's ids in mint order. Mints only add rows, so every version the index has a
/// ledger state for is read as it was.
pub(super) async fn minted_ids(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateNonFungibleIdsRequest>(&body, &api.network)?;
    let (resource, resource_address) = parse_typed(&value, RESOURCE_ADDRESS, NON_FUNGIBLE, &api)?;
    let limit = parse_limit(&value);
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let Pinned { state, .. } = pinned(&api, at_version, &[(&resource, &resource_address)])?;
        let (total_count, items, next_cursor) = minted_page(
            &api.store,
            &resource,
            state.state_version,
            (cursor.as_deref(), limit),
        )
        .map_err(unread)?;
        let page = NonFungibleIdsResponse {
            ledger_state: state,
            resource_address,
            non_fungible_ids: NonFungibleIdsCollection {
                total_count,
                next_cursor,
                items,
            },
        };
        ok_page(page)
    })
    .await
}
