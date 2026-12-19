//! The entity page routes: fungibles, non-fungibles, their vaults and ids.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::AddressBech32Encoder;
use radix_common::types::{EntityType, NodeId};
use serde_json::Value;

use crate::fungibles::{FungiblesRequest, PAGE_SIZE, page_from_rows, vaults_page_from_rows};
use crate::http::ApiState;
use crate::http::details;
use crate::http::errors::{internal, invalid_entity};
use crate::http::parse::{
    ADDRESS, RESOURCE_ADDRESS, VAULT_ADDRESS, parse_address, parse_body, parse_level, parse_paging,
    resolve_at,
};
use crate::http::reads::{Answer, blocking, page_with_metadata, read_entity};
use crate::location::holder;
use crate::non_fungibles::{
    NonFungiblesRequest, ids_page, non_fungibles_page, resource_vaults_page,
};
use crate::shapes;

pub(super) async fn fungibles(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateEntityFungiblesPageRequest>(&body, &api.network)?;
    let (owner, address) = parse_address(&value, ADDRESS, &api.network)?;
    let per_vault = parse_level(&value);
    let explicit = details::parse_explicit(&value)?;
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let (state, rows) = read_entity(
            &api,
            (&owner, &[(&owner, &address)]),
            at_version,
            (EntityType::InternalFungibleVault, false),
        )?;
        let request = FungiblesRequest {
            owner,
            address: &address,
            per_vault,
            cursor: cursor.as_deref(),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let at = state.state_version;
        let page = page_from_rows(rows, &enc, state, &request)
            .map_err(|_| internal("the index does not read"))?;
        Ok(page_with_metadata(&api, &enc, page, explicit.as_ref(), at))
    })
    .await
}

pub(super) async fn non_fungibles(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateEntityNonFungiblesPageRequest>(&body, &api.network)?;
    let (owner, address) = parse_address(&value, ADDRESS, &api.network)?;
    let per_vault = parse_level(&value);
    let explicit = details::parse_explicit(&value)?;
    let include_ids = value
        .get("opt_ins")
        .and_then(|o| o.get("non_fungible_include_nfids"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let (state, rows) = read_entity(
            &api,
            (&owner, &[(&owner, &address)]),
            at_version,
            (
                EntityType::InternalNonFungibleVault,
                per_vault && include_ids,
            ),
        )?;
        let request = NonFungiblesRequest {
            address: &address,
            per_vault,
            include_ids,
            cursor: cursor.as_deref(),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let at = state.state_version;
        let page = non_fungibles_page(&api.store, rows, &enc, state, &request)
            .map_err(|_| internal("the index does not read"))?;
        Ok(page_with_metadata(&api, &enc, page, explicit.as_ref(), at))
    })
    .await
}

/// An entity and its address as asked.
type Named = (NodeId, String);

/// `address` and `resource_address`, the resource a non-fungible one (else `InvalidEntityError`).
fn parse_owner_and_nf_resource(value: &Value, api: &ApiState) -> Result<(Named, Named), Response> {
    let owner = parse_address(value, ADDRESS, &api.network)?;
    let (resource, resource_address) = parse_address(value, RESOURCE_ADDRESS, &api.network)?;
    if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
        return Err(invalid_entity(&resource_address));
    }
    Ok((owner, (resource, resource_address)))
}

pub(super) async fn non_fungible_vaults(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value =
        parse_body::<shapes::StateEntityNonFungibleResourceVaultsPageRequest>(&body, &api.network)?;
    let ((owner, address), (resource, resource_address)) =
        parse_owner_and_nf_resource(&value, &api)?;
    let include_ids = value
        .get("opt_ins")
        .and_then(|o| o.get("non_fungible_include_nfids"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let (state, rows) = read_entity(
            &api,
            (
                &owner,
                &[(&owner, &address), (&resource, &resource_address)],
            ),
            at_version,
            (EntityType::InternalNonFungibleVault, include_ids),
        )?;
        let enc = AddressBech32Encoder::new(&api.network);
        let page = resource_vaults_page(
            &api.store,
            rows,
            &enc,
            state,
            (&owner, &resource),
            (cursor.as_deref(), include_ids),
        )
        .map_err(|_| internal("the index does not read"))?;
        Ok((StatusCode::OK, axum::Json(page)).into_response())
    })
    .await
}

/// `limit_per_page`: 100 when absent, at most 100, and above 0 (the Gateway's validator).
pub(super) fn parse_limit(value: &Value) -> usize {
    value
        .get("limit_per_page")
        .and_then(Value::as_u64)
        .map_or(PAGE_SIZE, |n| {
            usize::try_from(n).map_or(PAGE_SIZE, |n| n.min(PAGE_SIZE))
        })
}

pub(super) async fn non_fungible_ids(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateEntityNonFungibleIdsPageRequest>(&body, &api.network)?;
    let ((owner, _), (resource, _)) = parse_owner_and_nf_resource(&value, &api)?;
    let (vault, vault_address) = parse_address(&value, VAULT_ADDRESS, &api.network)?;
    if !matches!(
        vault.entity_type(),
        Some(EntityType::InternalNonFungibleVault | EntityType::InternalFungibleVault)
    ) {
        return Err(invalid_entity(&vault_address));
    }
    let limit = parse_limit(&value);
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        // The Gateway reads the vault's ids whoever holds it, whatever `address` and
        // `resource_address` say (it echoes them): read the entity that holds it.
        let holder = match holder(&api.store, &vault) {
            Ok(holder) => holder.unwrap_or(owner),
            Err(_) => return Err(internal("the index does not read")),
        };
        let (state, rows) = read_entity(
            &api,
            (&holder, &[]),
            at_version,
            (EntityType::InternalNonFungibleVault, true),
        )?;
        let enc = AddressBech32Encoder::new(&api.network);
        let page = ids_page(
            &api.store,
            &rows,
            &enc,
            state,
            (&owner, &resource, &vault),
            (cursor.as_deref(), limit),
        )
        .map_err(|_| internal("the index does not read"))?;
        Ok((StatusCode::OK, axum::Json(page)).into_response())
    })
    .await
}

pub(super) async fn fungible_vaults(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value =
        parse_body::<shapes::StateEntityFungibleResourceVaultsPageRequest>(&body, &api.network)?;
    let (owner, address) = parse_address(&value, ADDRESS, &api.network)?;
    let (resource, resource_address) = parse_address(&value, RESOURCE_ADDRESS, &api.network)?;
    // The Gateway looks the resource up as a fungible resource and refuses any other entity.
    if resource.entity_type() != Some(EntityType::GlobalFungibleResourceManager) {
        return Err(invalid_entity(&resource_address));
    }
    let (cursor, at_version) = parse_paging(&value)?;
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let (state, rows) = read_entity(
            &api,
            (
                &owner,
                &[(&owner, &address), (&resource, &resource_address)],
            ),
            at_version,
            (EntityType::InternalFungibleVault, false),
        )?;
        let enc = AddressBech32Encoder::new(&api.network);
        let page = vaults_page_from_rows(rows, &enc, state, (&owner, &resource), cursor.as_deref())
            .map_err(|_| internal("the index does not read"))?;
        Ok((StatusCode::OK, axum::Json(page)).into_response())
    })
    .await
}
