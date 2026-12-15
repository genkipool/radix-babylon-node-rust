//! The entity page routes: fungibles, non-fungibles, their vaults and ids.

use super::*;

pub(super) async fn fungibles(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityFungiblesPageRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (owner, address) = match parse_address(&value, ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let per_vault = parse_level(&value);
    let explicit = match details::parse_explicit(&value) {
        Ok(keys) => keys,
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
        let (state, rows) = match read_entity(
            &api,
            (&owner, &[(&owner, &address)]),
            at_version,
            (EntityType::InternalFungibleVault, false),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let request = FungiblesRequest {
            owner,
            address: &address,
            per_vault,
            cursor: cursor.as_deref(),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let at = state.state_version;
        match page_from_rows(rows, &enc, state, &request) {
            Ok(page) => page_with_metadata(&api, &enc, page, explicit.as_ref(), at),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}

pub(super) async fn non_fungibles(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityNonFungiblesPageRequest>(&body, &api.network)
    {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (owner, address) = match parse_address(&value, ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let per_vault = parse_level(&value);
    let explicit = match details::parse_explicit(&value) {
        Ok(keys) => keys,
        Err(refusal) => return refusal,
    };
    let include_ids = value
        .get("opt_ins")
        .and_then(|o| o.get("non_fungible_include_nfids"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let (state, rows) = match read_entity(
            &api,
            (&owner, &[(&owner, &address)]),
            at_version,
            (
                EntityType::InternalNonFungibleVault,
                per_vault && include_ids,
            ),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let request = NonFungiblesRequest {
            address: &address,
            per_vault,
            include_ids,
            cursor: cursor.as_deref(),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let at = state.state_version;
        match non_fungibles_page(&api.store, rows, &enc, state, &request) {
            Ok(page) => page_with_metadata(&api, &enc, page, explicit.as_ref(), at),
            Err(_) => internal("the index does not read"),
        }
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

pub(super) async fn non_fungible_vaults(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityNonFungibleResourceVaultsPageRequest>(
        &body,
        &api.network,
    ) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let ((owner, address), (resource, resource_address)) =
        match parse_owner_and_nf_resource(&value, &api) {
            Ok(parsed) => parsed,
            Err(refusal) => return refusal,
        };
    let include_ids = value
        .get("opt_ins")
        .and_then(|o| o.get("non_fungible_include_nfids"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let (state, rows) = match read_entity(
            &api,
            (
                &owner,
                &[(&owner, &address), (&resource, &resource_address)],
            ),
            at_version,
            (EntityType::InternalNonFungibleVault, include_ids),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let enc = AddressBech32Encoder::new(&api.network);
        match resource_vaults_page(
            &api.store,
            rows,
            &enc,
            state,
            (&owner, &resource),
            (cursor.as_deref(), include_ids),
        ) {
            Ok(page) => (StatusCode::OK, axum::Json(page)).into_response(),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}

/// `limit_per_page`: 100 when absent, at most 100, and above 0 (the Gateway's validator).
pub(super) fn parse_limit(value: &Value) -> Result<usize, Response> {
    match value.get("limit_per_page") {
        None | Some(Value::Null) => Ok(PAGE_SIZE),
        Some(limit) => match limit.as_i64() {
            Some(n) if n > 0 => Ok(usize::try_from(n).map_or(PAGE_SIZE, |n| n.min(PAGE_SIZE))),
            _ => Err(invalid(one(
                "LimitPerPage",
                "'Limit Per Page' must be greater than '0'.",
            ))),
        },
    }
}

pub(super) async fn non_fungible_ids(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value =
        match parse_body::<shapes::StateEntityNonFungibleIdsPageRequest>(&body, &api.network) {
            Ok(value) => value,
            Err(refusal) => return refusal,
        };
    let ((owner, _), (resource, _)) = match parse_owner_and_nf_resource(&value, &api) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let (vault, vault_address) = match parse_address(&value, VAULT_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    if !matches!(
        vault.entity_type(),
        Some(EntityType::InternalNonFungibleVault | EntityType::InternalFungibleVault)
    ) {
        return invalid_entity(&vault_address);
    }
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
        // The Gateway reads the vault's ids whoever holds it, whatever `address` and
        // `resource_address` say (it echoes them): read the entity that holds it.
        let holder = match holder(&api.store, &vault) {
            Ok(holder) => holder.unwrap_or(owner),
            Err(_) => return internal("the index does not read"),
        };
        let (state, rows) = match read_entity(
            &api,
            (&holder, &[]),
            at_version,
            (EntityType::InternalNonFungibleVault, true),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let enc = AddressBech32Encoder::new(&api.network);
        match ids_page(
            &api.store,
            &rows,
            &enc,
            state,
            (&owner, &resource, &vault),
            (cursor.as_deref(), limit),
        ) {
            Ok(page) => (StatusCode::OK, axum::Json(page)).into_response(),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}

pub(super) async fn fungible_vaults(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityFungibleResourceVaultsPageRequest>(
        &body,
        &api.network,
    ) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (owner, address) = match parse_address(&value, ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let (resource, resource_address) = match parse_address(&value, RESOURCE_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    // The Gateway looks the resource up as a fungible resource and refuses any other entity.
    if resource.entity_type() != Some(EntityType::GlobalFungibleResourceManager) {
        return invalid_entity(&resource_address);
    }
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let (state, rows) = match read_entity(
            &api,
            (
                &owner,
                &[(&owner, &address), (&resource, &resource_address)],
            ),
            at_version,
            (EntityType::InternalFungibleVault, false),
        ) {
            Ok(read) => read,
            Err(refusal) => return refusal,
        };
        let enc = AddressBech32Encoder::new(&api.network);
        match vaults_page_from_rows(rows, &enc, state, (&owner, &resource), cursor.as_deref()) {
            Ok(page) => (StatusCode::OK, axum::Json(page)).into_response(),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}
