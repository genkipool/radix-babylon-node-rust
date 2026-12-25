//! `/state/package/page/blueprints` and `/state/package/page/codes`' handlers: the request checked as the Gateway's
//! `StatePackageBlueprintPageRequestValidator` checks it, the package looked up as its
//! `GetEntity<GlobalPackageEntity>` does, the page sized as its `ResolveHeavyPageSize`, then
//! read with [`crate::blueprints`] or [`crate::codes`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use radix_common::types::{EntityType, NodeId};
use serde_json::Value;

use super::at_state::pinned;
use crate::blueprints::blueprints_page;
use crate::codes::codes_page;
use crate::http::ApiState;
use crate::http::entity_routes::parse_limit;
use crate::http::errors::{entity_not_found, invalid_entity, null_result, unread};
use crate::http::parse::{AddressField, parse_address, parse_body, parse_paging};
use crate::http::reads::{Answer, Reading, bad_cursor, blocking, ok_page};
use crate::metadata::{Lookup, lookup};
use crate::model::LedgerState;
use crate::nf_data::DataError;
use crate::paging::read_offset;
use crate::shapes;

const PACKAGE_ADDRESS: AddressField = ("package_address", "PackageAddress", "Package Address");

/// The Gateway's `DefaultHeavyCollectionsPageSize` and `MaxHeavyCollectionsPageSize`.
const HEAVY_DEFAULT: i32 = 10;
const HEAVY_MAX: i32 = 20;

/// `limit_per_page` as `ResolveHeavyPageSize` takes it: the default when absent, else at most
/// the maximum (above 0, which the validator checks).
fn heavy_limit(value: &Value) -> i32 {
    match value.get("limit_per_page") {
        None | Some(Value::Null) => HEAVY_DEFAULT,
        Some(_) => i32::try_from(parse_limit(value)).map_or(HEAVY_MAX, |n| n.min(HEAVY_MAX)),
    }
}

/// A page of a package: the request checked (`R`, its validator), the package looked up at the
/// asked version, then `read` with the store, the package and its address, the state and the
/// (offset, limit); its `None` is the Gateway's null result.
async fn package_page<R, P, F>(api: Arc<ApiState>, body: Bytes, read: F) -> Answer
where
    R: shapes::Shape,
    P: serde::Serialize,
    F: FnOnce(
            &Reading<'_>,
            (&NodeId, String),
            LedgerState,
            (i32, i32),
        ) -> Result<Option<P>, DataError>
        + Send
        + 'static,
{
    let value = parse_body::<R>(&body, &api.network)?;
    let (package, address) = parse_address(&value, PACKAGE_ADDRESS, &api.network)?;
    let limit = heavy_limit(&value);
    let (cursor, at_version) = parse_paging(&value)?;
    let Some(offset) = read_offset(cursor.as_deref()) else {
        return Err(bad_cursor());
    };
    blocking(api, move |api| -> Answer {
        let state = pinned(api, at_version, &[(&package, &address)])?.state;
        match lookup(&api.store, &package, state.state_version) {
            Ok(Lookup::Exists | Lookup::PreAllocated) => {}
            Ok(Lookup::NotFound) => return Err(entity_not_found(&address)),
            Err(e) => return Err(unread(e)),
        }
        if package.entity_type() != Some(EntityType::GlobalPackage) {
            return Err(invalid_entity(&address));
        }
        match read(api, (&package, address), state, (offset, limit)) {
            Ok(Some(page)) => ok_page(page),
            Ok(None) => Ok(null_result()),
            Err(e) => Err(unread(e)),
        }
    })
    .await
}

/// A package's blueprints, last written first, a page at a time.
pub(super) async fn blueprints(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    package_page::<shapes::StatePackageBlueprintPageRequest, _, _>(
        api,
        body,
        |api, package, state, page| {
            let enc = api.encoder();
            blueprints_page(&api.store, &enc, package, state, page)
        },
    )
    .await
}

/// A package's codes, last written first, a page at a time.
pub(super) async fn codes(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    package_page::<shapes::StatePackageCodePageRequest, _, _>(
        api,
        body,
        |api, package, state, page| codes_page(&api.store, package, state, page),
    )
    .await
}

#[cfg(test)]
mod tests;
