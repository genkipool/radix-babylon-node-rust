//! The `/extensions` routes' handlers: requests checked as the Gateway's validators check them,
//! then read with [`crate::role_badges`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radix_common::types::NodeId;
use serde::Serialize;
use serde_json::Value;

use crate::fungibles::PAGE_SIZE;
use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::errors::{entity_not_found, invalid_entity, other_error, unread};
use crate::http::parse::{RESOURCE_ADDRESS, parse_address, parse_body};
use crate::http::reads::{Answer, Reading, blocking, ok_page};
use crate::metadata::{Lookup, lookup};
use crate::role_badges::{AskingPage, asked_badge, asking_page, badges_known, read_start};
use crate::shapes;

/// The Gateway's `MaxHeavyCollectionsPageSize`: the entities told of each requirement looked up.
const LOOKUP_ENTITIES: usize = 20;

/// `EntitiesByRoleRequirementLookupCollection`.
#[derive(Serialize)]
struct Asked {
    #[serde(flatten)]
    page: AskingPage,
    requirement: Requirement,
}

/// A requirement, as it was asked.
#[derive(Serialize)]
struct Requirement {
    resource_address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    non_fungible_id: Option<String>,
}

#[derive(Serialize)]
struct Items {
    items: Vec<Asked>,
}

/// `limit_per_page` as `ResolvePageSize` takes it: the default when absent, else at most the
/// maximum. `None` for a negative one: -1 gives the Gateway's empty page, and so do the others
/// here, which fail there (see docs/OFFICIAL-ISSUES.md).
fn unchecked_limit(value: &Value) -> Option<usize> {
    match value.get("limit_per_page").and_then(Value::as_i64) {
        None => Some(PAGE_SIZE),
        Some(limit) => usize::try_from(limit).ok().map(|n| n.min(PAGE_SIZE)),
    }
}

/// The requirement's resource and id.
fn parse_requirement(value: &Value, api: &ApiState) -> Result<(NodeId, Requirement), Response> {
    let (entity, resource_address) = parse_address(value, RESOURCE_ADDRESS, &api.network)?;
    let id = value.get("non_fungible_id").and_then(Value::as_str);
    let requirement = Requirement {
        resource_address,
        non_fungible_id: id.map(str::to_owned),
    };
    Ok((entity, requirement))
}

/// That the index is up to date and holds every rule's badges, and that `asked` are all entities
/// on the ledger (the Gateway's 404 for the first that is not).
fn ready_for<'a>(
    index: &Reading<'_>,
    asked: impl IntoIterator<Item = &'a (NodeId, Requirement)>,
) -> Result<(), Response> {
    let at = pinned(index, None, &[])?.state.state_version;
    for (entity, requirement) in asked {
        if !matches!(
            lookup(&index.store, entity, at).map_err(unread)?,
            Lookup::Exists
        ) {
            return Err(entity_not_found(&requirement.resource_address));
        }
    }
    if badges_known(&index.store).map_err(unread)? {
        return Ok(());
    }
    Err(other_error(
        "this index does not hold the badges that access rules asked for from genesis: it was made \
         from a node's state, or before it kept them"
            .into(),
    ))
}

/// The entities whose access rules ever asked for a badge, a page at a time.
pub(super) async fn role_requirement_page(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::EntitiesByRoleRequirementPageRequest>(&body, &api.network)?;
    let asked = parse_requirement(&value, &api)?;
    let start = read_start(value.get("cursor").and_then(Value::as_str));
    let limit = unchecked_limit(&value);
    blocking(api, move |index| -> Answer {
        ready_for(index, [&asked])?;
        let (resource, requirement) = asked;
        if !resource.is_global_resource_manager() {
            return Err(invalid_entity(&requirement.resource_address));
        }
        let badge = asked_badge(&resource, requirement.non_fungible_id.as_deref());
        let paging = (start, limit);
        let page = asking_page(&index.store, &index.encoder(), badge.as_ref(), paging);
        ok_page(page.map_err(unread)?)
    })
    .await
}

/// The first entities whose access rules ever asked for each of some badges.
pub(super) async fn role_requirement_lookup(
    State(api): State<Arc<ApiState>>,
    body: Bytes,
) -> Answer {
    let value = parse_body::<shapes::EntitiesByRoleRequirementLookupRequest>(&body, &api.network)?;
    let requirements = value.get("requirements").and_then(Value::as_array);
    let asked = requirements
        .into_iter()
        .flatten()
        .map(|requirement| parse_requirement(requirement, &api))
        .collect::<Result<Vec<_>, _>>()?;
    blocking(api, move |index| -> Answer {
        ready_for(index, &asked)?;
        let encoder = index.encoder();
        let items = asked
            .into_iter()
            .map(|(resource, requirement)| {
                let badge = asked_badge(&resource, requirement.non_fungible_id.as_deref());
                let paging = ((0, 0), Some(LOOKUP_ENTITIES));
                let page = asking_page(&index.store, &encoder, badge.as_ref(), paging)?;
                Ok(Asked { page, requirement })
            })
            .collect::<Result<_, crate::nf_data::DataError>>()
            .map_err(unread)?;
        ok_page(Items { items })
    })
    .await
}
