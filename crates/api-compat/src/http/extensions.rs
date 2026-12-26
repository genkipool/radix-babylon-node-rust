//! The `/extensions` routes' handlers: requests checked as the Gateway's validators check them,
//! then read with [`crate::role_badges`], [`crate::holders`] and [`crate::implicit`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radix_common::types::NodeId;
use radixd_index_store::{BADGES_FROM_GENESIS, HOLDERS_KNOWN, IMPLICIT_FROM_GENESIS, Rows, Table};
use serde::Serialize;
use serde_json::Value;

use crate::fungibles::PAGE_SIZE;
use crate::holders::{self, holders_page};
use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::errors::{entity_not_found, invalid, invalid_entity, one, other_error, unread};
use crate::http::parse::{RESOURCE_ADDRESS, parse_address, parse_body};
use crate::http::reads::{Answer, Reading, blocking, ok_page};
use crate::implicit::{Resolved, resolved};
use crate::metadata::{Lookup, lookup};
use crate::role_badges::{AskingPage, asked_badge, asking_page, read_start};
use crate::shapes;

/// The Gateway's `MaxHeavyCollectionsPageSize`: the entities told of each requirement looked up.
const LOOKUP_ENTITIES: usize = 20;

/// The most holders a page has (`ResourceHoldersMaxPageSize`).
const MAX_HOLDERS: usize = 1000;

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

/// `ImplicitRequirementsLookupCollectionItem`.
#[derive(Serialize)]
struct Implicit {
    requirement: Requirement,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolved: Option<Resolved>,
}

#[derive(Serialize)]
struct ImplicitItems {
    resolved_requirements: Vec<Implicit>,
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

/// Each of a request's `requirements`.
fn parse_requirements(
    value: &Value,
    api: &ApiState,
) -> Result<Vec<(NodeId, Requirement)>, Response> {
    let requirements = value.get("requirements").and_then(Value::as_array);
    let requirements = requirements.into_iter().flatten();
    requirements
        .map(|one| parse_requirement(one, api))
        .collect()
}

/// What an index may lack: the mark it has when it does not, and what it says when it does.
type Kept = (&'static [u8], &'static str);

const BADGES: Kept = (
    BADGES_FROM_GENESIS,
    "this index does not hold the badges that access rules asked for from genesis: it was made \
     from a node's state, or before it kept them",
);

const HOLDERS: Kept = (
    HOLDERS_KNOWN,
    "this index does not hold who holds each resource: it was made before it kept them",
);

const IMPLICIT: Kept = (
    IMPLICIT_FROM_GENESIS,
    "this index does not hold what each implicit badge stands for from genesis: it was made from \
     a node's state, or before it kept them",
);

/// That the index is up to date and holds what is `kept`, and that `asked` are all entities on the
/// ledger (the Gateway's 404 for the first that is not).
fn ready_for<'a>(
    index: &Reading<'_>,
    (mark, lacking): Kept,
    asked: impl IntoIterator<Item = (&'a NodeId, &'a str)>,
) -> Result<(), Response> {
    let at = pinned(index, None, &[])?.state.state_version;
    for (entity, address) in asked {
        if !matches!(
            lookup(&index.store, entity, at).map_err(unread)?,
            Lookup::Exists
        ) {
            return Err(entity_not_found(address));
        }
    }
    let marked = index.store.lookup(Table::Checkpoint, mark);
    match marked.map_err(unread)? {
        Some(_) => Ok(()),
        None => Err(other_error(lacking.into())),
    }
}

/// The entities whose access rules ever asked for a badge, a page at a time.
pub(super) async fn role_requirement_page(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::EntitiesByRoleRequirementPageRequest>(&body, &api.network)?;
    let asked = parse_requirement(&value, &api)?;
    let start = read_start(value.get("cursor").and_then(Value::as_str));
    let limit = unchecked_limit(&value);
    blocking(api, move |index| -> Answer {
        let (resource, requirement) = asked;
        ready_for(index, BADGES, [(&resource, &*requirement.resource_address)])?;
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
    let asked = parse_requirements(&value, &api)?;
    blocking(api, move |index| -> Answer {
        let entities = asked
            .iter()
            .map(|(entity, r)| (entity, &*r.resource_address));
        ready_for(index, BADGES, entities)?;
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

/// What each of some of the engine's own badges stands for.
pub(super) async fn implicit_requirements(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::ImplicitRequirementsLookupRequest>(&body, &api.network)?;
    let asked = parse_requirements(&value, &api)?;
    blocking(api, move |index| -> Answer {
        ready_for(index, IMPLICIT, [])?;
        let encoder = index.encoder();
        let resolved_requirements = asked
            .into_iter()
            .map(|(resource, requirement)| {
                let id = requirement.non_fungible_id.as_deref();
                let resolved = resolved(&index.store, &encoder, &resource, id)?;
                Ok(Implicit {
                    requirement,
                    resolved,
                })
            })
            .collect::<Result<_, crate::nf_data::DataError>>()
            .map_err(unread)?;
        ok_page(ImplicitItems {
            resolved_requirements,
        })
    })
    .await
}

/// Who holds a resource, the largest amount first, a page at a time.
pub(super) async fn resource_holders(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::ResourceHoldersRequest>(&body, &api.network)?;
    let asked = parse_address(&value, RESOURCE_ADDRESS, &api.network)?;
    let cursor = value.get("cursor").and_then(Value::as_str);
    let Some(start) = holders::read_start(cursor, &api.network) else {
        return Err(invalid(one(
            "Cursor",
            "'Cursor' holds no number under 'b'.",
        )));
    };
    let limit = value.get("limit_per_page").and_then(Value::as_u64);
    let limit = limit.map_or(PAGE_SIZE, |n| {
        usize::try_from(n).map_or(MAX_HOLDERS, |n| n.min(MAX_HOLDERS))
    });
    blocking(api, move |index| -> Answer {
        let (resource, address) = asked;
        ready_for(index, HOLDERS, [(&resource, &*address)])?;
        if !resource.is_global_resource_manager() {
            return Err(invalid_entity(&address));
        }
        let page = holders_page(&index.store, &index.encoder(), &resource, (&start, limit));
        ok_page(page.map_err(unread)?)
    })
    .await
}
