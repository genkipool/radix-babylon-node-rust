//! `/state/package/page/blueprints` and `/state/package/page/codes`' handlers: the request checked as the Gateway's
//! `StatePackageBlueprintPageRequestValidator` checks it, the package looked up as its
//! `GetEntity<GlobalPackageEntity>` does, the page sized as its `ResolveHeavyPageSize`, then
//! read with [`crate::blueprints`] or [`crate::codes`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::AddressBech32Encoder;
use radix_common::types::{EntityType, NodeId};
use serde_json::Value;

use super::kv::{not_yet_created, state_for};
use super::{
    AddressField, ApiState, bad_cursor, blocking, entity_not_found, internal, invalid_entity,
    null_result, parse_address, parse_body, parse_limit, parse_paging, resolve_at,
};
use crate::account_rules::read_offset;
use crate::blueprints::blueprints_page;
use crate::codes::codes_page;
use crate::metadata::{Lookup, lookup};
use crate::model::LedgerState;
use crate::nf_data::DataError;
use crate::shapes;

const PACKAGE_ADDRESS: AddressField = ("package_address", "PackageAddress", "Package Address");

/// The Gateway's `DefaultHeavyCollectionsPageSize` and `MaxHeavyCollectionsPageSize`.
const HEAVY_DEFAULT: i32 = 10;
const HEAVY_MAX: i32 = 20;

/// `limit_per_page` as `ResolveHeavyPageSize` takes it: the default when absent, else at most
/// the maximum (above 0, which the validator checks).
fn heavy_limit(value: &Value) -> Result<i32, Response> {
    let asked = parse_limit(value)?;
    Ok(match value.get("limit_per_page") {
        None | Some(Value::Null) => HEAVY_DEFAULT,
        Some(_) => i32::try_from(asked).map_or(HEAVY_MAX, |n| n.min(HEAVY_MAX)),
    })
}

/// A page of a package: the request checked (`R`, its validator), the package looked up at the
/// asked version, then `read` with the store, the package and its address, the state and the
/// (offset, limit); its `None` is the Gateway's null result.
async fn package_page<R, P, F>(api: Arc<ApiState>, body: Bytes, read: F) -> Response
where
    R: shapes::Shape,
    P: serde::Serialize,
    F: FnOnce(
            &ApiState,
            (&NodeId, String),
            LedgerState,
            (i32, i32),
        ) -> Result<Option<P>, DataError>
        + Send
        + 'static,
{
    let value = match parse_body::<R>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (package, address) = match parse_address(&value, PACKAGE_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let limit = match heavy_limit(&value) {
        Ok(limit) => limit,
        Err(refusal) => return refusal,
    };
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    let Some(offset) = read_offset(cursor.as_deref()) else {
        return bad_cursor();
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let state = match state_for(&api, at_version) {
            Ok(state) => state,
            Err(refusal) => {
                return not_yet_created(&api, &package, &address, at_version).unwrap_or(refusal);
            }
        };
        match lookup(&api.store, &package, state.state_version) {
            Ok(Lookup::Exists | Lookup::PreAllocated) => {}
            Ok(Lookup::NotFound) => return entity_not_found(&address),
            Err(_) => return internal("the index does not read"),
        }
        if package.entity_type() != Some(EntityType::GlobalPackage) {
            return invalid_entity(&address);
        }
        match read(&api, (&package, address), state, (offset, limit)) {
            Ok(Some(page)) => (StatusCode::OK, axum::Json(page)).into_response(),
            Ok(None) => null_result(),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}

/// A package's blueprints, last written first, a page at a time.
pub(super) async fn blueprints(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    package_page::<shapes::StatePackageBlueprintPageRequest, _, _>(
        api,
        body,
        |api, package, state, page| {
            let enc = AddressBech32Encoder::new(&api.network);
            blueprints_page(&api.store, &enc, package, state, page)
        },
    )
    .await
}

/// A package's codes, last written first, a page at a time.
pub(super) async fn codes(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    package_page::<shapes::StatePackageCodePageRequest, _, _>(
        api,
        body,
        |api, package, state, page| codes_page(&api.store, package, state, page),
    )
    .await
}

#[cfg(test)]
#[path = "http_packages_tests.rs"]
mod tests;
