//! The non-fungible routes: locations, data and minted ids.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use radix_common::address::AddressBech32Encoder;
use radix_common::types::EntityType;

use crate::http::entity_routes::parse_limit;
use crate::http::errors::{entity_not_found, internal, invalid, invalid_entity, not_synced, one};
use crate::http::kv::first_not_yet_created;
use crate::http::parse::{
    RESOURCE_ADDRESS, parse_address, parse_at_version, parse_body, parse_paging, resolve_at,
};
use crate::http::reads::{Answer, blocking};
use crate::http::{ApiState, check_lag, not_readable, parse_ids};
use crate::ledger::{ledger_state, ledger_state_at};
use crate::location::locate;
use crate::minted::minted_page;
use crate::model::{
    NonFungibleDataResponse, NonFungibleIdsCollection, NonFungibleIdsResponse,
    NonFungibleLocationPage,
};
use crate::nf_data::{DataError, id_type, id_type_name, read_data};
use crate::shapes;

pub(super) async fn non_fungible_location(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateNonFungibleLocationRequest>(&body, &api.network)?;
    let (resource, resource_address) = parse_address(&value, RESOURCE_ADDRESS, &api.network)?;
    if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
        return Err(invalid_entity(&resource_address));
    }
    let ids = parse_ids(&value);
    let at_version = parse_at_version(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let network = &api.network.logical_name;
        let current = match ledger_state(&api.store, network) {
            Ok(Some(state)) => state,
            Ok(None) => return Err(not_synced()),
            Err(_) => return Err(internal("the ledger state does not read")),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let items = match locate(&api.store, &enc, &resource, &ids) {
            Ok(items) => items,
            Err(_) => return Err(internal("the index does not read")),
        };
        let state = match at_version {
            None => {
                check_lag(&api, "Read")?;
                current
            }
            Some(at) if at == current.state_version => current,
            Some(at) => {
                // Only the current location is kept: an earlier version is answered while no
                // asked id has moved since.
                let then = match ledger_state_at(&api.store, network, at) {
                    Ok(then) => then.filter(|_| at < current.state_version),
                    Err(_) => return Err(internal("the ledger state does not read")),
                };
                let moved = items.iter().any(|i| i.last_updated_at_state_version > at);
                match then {
                    Some(then) if !moved => then,
                    _ => {
                        let asked = [(&resource, resource_address.as_str())];
                        return Err(first_not_yet_created(&api, &asked, at_version)
                            .unwrap_or_else(|| {
                                invalid(one("AtLedgerState", not_readable(at, &current)))
                            }));
                    }
                }
            }
        };
        let page = NonFungibleLocationPage {
            ledger_state: state,
            resource_address,
            non_fungible_ids: items,
        };
        Ok((StatusCode::OK, axum::Json(page)).into_response())
    })
    .await
}

/// Each asked id's data at a version. Data writes are kept with their versions, so a version is
/// read as it was unless an asked id's state then is only known from later (seeded ids).
pub(super) async fn non_fungible_data(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateNonFungibleDataRequest>(&body, &api.network)?;
    let (resource, resource_address) = parse_address(&value, RESOURCE_ADDRESS, &api.network)?;
    if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
        return Err(invalid_entity(&resource_address));
    }
    let ids = parse_ids(&value);
    let at_version = parse_at_version(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let network = &api.network.logical_name;
        let current = match ledger_state(&api.store, network) {
            Ok(Some(state)) => state,
            Ok(None) => return Err(not_synced()),
            Err(_) => return Err(internal("the ledger state does not read")),
        };
        let state = match at_version {
            None => {
                check_lag(&api, "Read")?;
                current.clone()
            }
            Some(at) if at == current.state_version => current.clone(),
            Some(at) => match ledger_state_at(&api.store, network, at) {
                Ok(Some(then)) => then,
                Ok(None) => {
                    let asked = [(&resource, resource_address.as_str())];
                    return Err(
                        first_not_yet_created(&api, &asked, at_version).unwrap_or_else(|| {
                            invalid(one("AtLedgerState", not_readable(at, &current)))
                        }),
                    );
                }
                Err(_) => return Err(internal("the ledger state does not read")),
            },
        };
        let kind = match id_type(&api.store, &resource) {
            Ok(kind) => kind,
            Err(_) => return Err(entity_not_found(&resource_address)),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let items = match read_data(&api.store, &enc, &resource, &ids, state.state_version) {
            Ok(items) => items,
            Err(DataError::Unknowable) => {
                return Err(invalid(one(
                    "AtLedgerState",
                    not_readable(state.state_version, &current),
                )));
            }
            Err(_) => return Err(internal("the index does not read")),
        };
        let answer = NonFungibleDataResponse {
            ledger_state: state,
            resource_address,
            non_fungible_id_type: id_type_name(kind),
            non_fungible_ids: items,
        };
        Ok((StatusCode::OK, axum::Json(answer)).into_response())
    })
    .await
}

/// A resource's ids in mint order. Mints only add rows, so every version the index has a
/// ledger state for is read as it was.
pub(super) async fn minted_ids(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateNonFungibleIdsRequest>(&body, &api.network)?;
    let (resource, resource_address) = parse_address(&value, RESOURCE_ADDRESS, &api.network)?;
    if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
        return Err(invalid_entity(&resource_address));
    }
    let limit = parse_limit(&value);
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let network = &api.network.logical_name;
        let current = match ledger_state(&api.store, network) {
            Ok(Some(state)) => state,
            Ok(None) => return Err(not_synced()),
            Err(_) => return Err(internal("the ledger state does not read")),
        };
        let state = match at_version {
            None => {
                check_lag(&api, "Read")?;
                current
            }
            Some(at) if at == current.state_version => current,
            Some(at) => match ledger_state_at(&api.store, network, at) {
                Ok(Some(then)) => then,
                Ok(_) => {
                    let asked = [(&resource, resource_address.as_str())];
                    return Err(
                        first_not_yet_created(&api, &asked, at_version).unwrap_or_else(|| {
                            invalid(one("AtLedgerState", not_readable(at, &current)))
                        }),
                    );
                }
                Err(_) => return Err(internal("the ledger state does not read")),
            },
        };
        match minted_page(
            &api.store,
            &resource,
            state.state_version,
            (cursor.as_deref(), limit),
        ) {
            Ok((total_count, items, next_cursor)) => {
                let page = NonFungibleIdsResponse {
                    ledger_state: state,
                    resource_address,
                    non_fungible_ids: NonFungibleIdsCollection {
                        total_count,
                        next_cursor,
                        items,
                    },
                };
                Ok((StatusCode::OK, axum::Json(page)).into_response())
            }
            Err(_) => Err(internal("the index does not read")),
        }
    })
    .await
}
