//! `/state/entity/details`'s handler: the request checked as the Gateway's validators check it
//! (`StateEntityDetailsRequestValidator`, `StateEntityDetailsOptInsValidator`), then each entity
//! read as `EntityStateQuerier.EntityDetails` reads it.
//!
//! The Gateway's rules: 1 to 20 addresses, each of this network; at most 20 explicit metadata
//! keys, none blank nor over 100 characters. Addresses are looked up at the version: those of
//! entities the ledger holds then come first, in address order (the order the Gateway's lookup
//! returns them), then pre-allocated accounts and identities not on the ledger, in the order
//! asked; an address given twice is answered once; any other address is left out. Every entity
//! but a key-value store has its fungible and non-fungible resources (the first 100, each with
//! its first 100 vaults when aggregated per vault).

use std::collections::HashSet;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{Rows, Table};
use serde_json::Value;

use super::at_state::{Pinned, not_readable, pinned};
use crate::details::{ancestors, explicit_metadata, explicit_metadata_with, pre_allocated_details};
use crate::details_state::{DetailsOptIns, entity_details};
use crate::fungibles::{FungiblesRequest, PAGE_SIZE, page_from_rows};
use crate::http::ApiState;
use crate::http::errors::{internal, unread};
use crate::http::parse::{parse_at_version, parse_body, parse_level};
use crate::http::reads::{Answer, Reading, blocking, ok_page, rows_at};
use crate::kv::read_share;
use crate::metadata::{Lookup, lookup, metadata_page, pre_allocated_page};
use crate::model::{
    AncestorIdentities, EntityMetadataCollection, LedgerState, NonFungiblesPage,
    ResourcesCollection, StateEntityDetailsItem, StateEntityDetailsResponse,
};
use crate::non_fungibles::{NonFungiblesRequest, fill_ids, listed_vaults, non_fungibles_page};
use crate::shapes;
use crate::vault_details::{VaultDetailsError, vault_details};

mod request;
use request::Asked;
pub(super) use request::{Keys, opt_in, parse_addresses, parse_explicit};

/// An entity of the answer.
struct Found {
    node: NodeId,
    address: String,
    pre_allocated: bool,
}

/// The answer's entities: those the ledger holds at `at` in address order, then the
/// pre-allocated ones not on it in the order asked; each once.
fn entities(
    api: &Reading<'_>,
    enc: &AddressBech32Encoder,
    nodes: &[NodeId],
    at: u64,
) -> Result<Vec<Found>, Response> {
    let mut seen = HashSet::new();
    let mut held = Vec::new();
    let mut pre_allocated = Vec::new();
    for node in nodes {
        if !seen.insert(*node) {
            continue;
        }
        let address = enc
            .encode(node.as_bytes())
            .map_err(|_| internal("an address does not encode"))?;
        let found = |pre_allocated| Found {
            node: *node,
            address,
            pre_allocated,
        };
        match lookup(&api.store, node, at) {
            Ok(Lookup::Exists) => held.push(found(false)),
            Ok(Lookup::PreAllocated) => pre_allocated.push(found(true)),
            Ok(Lookup::NotFound) => {}
            Err(e) => return Err(unread(e)),
        }
    }
    held.sort_by(|a, b| a.address.cmp(&b.address));
    held.extend(pre_allocated);
    Ok(held)
}

/// The explicit metadata of the resource each item names (its `resource_address`).
pub(super) fn with_resource_metadata(
    api: &Reading<'_>,
    (enc, dec): (&AddressBech32Encoder, &AddressBech32Decoder),
    items: Vec<Value>,
    keys: Option<&Keys>,
    at: u64,
) -> Result<Vec<Value>, Response> {
    let Some(keys) = keys else {
        return Ok(items);
    };
    let mut seeker = api.store.seeker(Table::MetadataEntry);
    items
        .into_iter()
        .map(|mut item| {
            let resource = item
                .get("resource_address")
                .and_then(Value::as_str)
                .and_then(|a| dec.validate_and_decode(a).ok())
                .and_then(|(_, bytes)| bytes.try_into().ok().map(NodeId))
                .ok_or_else(|| internal("a resource address does not decode"))?;
            let found =
                explicit_metadata_with(&mut seeker, enc, &resource, keys, at).map_err(unread)?;
            if let Value::Object(fields) = &mut item {
                let found = serde_json::to_value(found)
                    .map_err(|_| internal("an answer does not write"))?;
                fields.insert("explicit_metadata".into(), found);
            }
            Ok(item)
        })
        .collect()
}

pub(super) fn to_values<T: serde::Serialize>(items: Vec<T>) -> Result<Vec<Value>, Response> {
    items
        .into_iter()
        .map(|i| serde_json::to_value(i).map_err(|_| internal("an answer does not write")))
        .collect()
}

/// Whether the entity's item has the resources it holds: a key-value store's has none, and a
/// pre-allocated entity's are empty.
fn has_resources(found: &Found) -> bool {
    !found.pre_allocated && found.node.entity_type() != Some(EntityType::InternalKeyValueStore)
}

/// Each entity's non-fungible resources at `state`, `None` for one without (see
/// [`has_resources`]), and the id entries that may be read of each vault whose ids are asked:
/// every vault of the answer shares them, so all are listed before any id is read.
fn non_fungibles(
    api: &Reading<'_>,
    enc: &AddressBech32Encoder,
    found: &[Found],
    (state, current): (&LedgerState, &LedgerState),
    asked: &Asked,
) -> Result<(Vec<Option<NonFungiblesPage>>, Option<usize>), Response> {
    let ids = asked.per_vault && asked.include_ids;
    let kind = (EntityType::InternalNonFungibleVault, ids);
    let mut pages = Vec::with_capacity(found.len());
    for entity in found {
        if !has_resources(entity) {
            pages.push(None);
            continue;
        }
        let rows = rows_at(api, &entity.node, kind, state.state_version, current)?;
        let request = NonFungiblesRequest {
            address: &entity.address,
            per_vault: asked.per_vault,
            cursor: None,
        };
        let page = non_fungibles_page(rows, enc, state.clone(), &request).map_err(unread)?;
        pages.push(Some(page));
    }
    if !asked.include_ids {
        return Ok((pages, None));
    }
    let asked_vaults = found
        .iter()
        .filter(|e| e.node.entity_type() == Some(EntityType::InternalNonFungibleVault))
        .count();
    let listed = pages.iter_mut().flatten().flat_map(listed_vaults).count();
    let share = read_share(asked_vaults + listed);
    let vaults = pages.iter_mut().flatten().flat_map(listed_vaults);
    fill_ids(&api.store, vaults, share).map_err(unread)?;
    Ok((pages, Some(share)))
}

/// The entity's fungible resources at `state`, and `non_fungibles` with its metadata.
fn resources(
    api: &Reading<'_>,
    (enc, dec): (&AddressBech32Encoder, &AddressBech32Decoder),
    (node, address): (&NodeId, &str),
    (state, current): (&LedgerState, &LedgerState),
    asked: &Asked,
    non_fungibles: NonFungiblesPage,
) -> Result<(ResourcesCollection, ResourcesCollection), Response> {
    let at = state.state_version;
    let rows = rows_at(
        api,
        node,
        (EntityType::InternalFungibleVault, false),
        at,
        current,
    )?;
    let request = FungiblesRequest {
        owner: *node,
        address,
        per_vault: asked.per_vault,
        cursor: None,
    };
    let page = page_from_rows(rows, enc, state.clone(), &request).map_err(unread)?;
    let fungibles = ResourcesCollection {
        total_count: page.total_count,
        next_cursor: page.next_cursor,
        items: with_resource_metadata(
            api,
            (enc, dec),
            to_values(page.items)?,
            asked.explicit.as_ref(),
            at,
        )?,
    };
    let non_fungibles = ResourcesCollection {
        total_count: non_fungibles.total_count,
        next_cursor: non_fungibles.next_cursor,
        items: with_resource_metadata(
            api,
            (enc, dec),
            to_values(non_fungibles.items)?,
            asked.explicit.as_ref(),
            at,
        )?,
    };
    Ok((fungibles, non_fungibles))
}

fn empty_collection() -> ResourcesCollection {
    ResourcesCollection {
        total_count: 0,
        next_cursor: None,
        items: Vec::new(),
    }
}

/// One entity's item at `state`, its non-fungible resources already read (see
/// [`non_fungibles`]).
fn item(
    api: &Reading<'_>,
    codec: (&AddressBech32Encoder, &AddressBech32Decoder),
    found: Found,
    (state, current): (&LedgerState, &LedgerState),
    asked: &Asked,
    (non_fungibles, ids_share): (Option<NonFungiblesPage>, Option<usize>),
    metadata_share: usize,
) -> Result<StateEntityDetailsItem, Response> {
    let (enc, _) = codec;
    let at = state.state_version;
    let Found {
        ref node,
        address,
        pre_allocated,
    } = found;
    let (total_count, items, next_cursor) = if pre_allocated {
        pre_allocated_page(node, enc)
            .ok_or_else(|| internal("the pre-allocated entity's metadata does not encode"))?
    } else {
        metadata_page(&api.store, enc, node, at, (None, PAGE_SIZE), metadata_share)
            .map_err(unread)?
    };
    let explicit = match &asked.explicit {
        None => None,
        Some(_) if pre_allocated => Some(EntityMetadataCollection {
            total_count: 0,
            next_cursor: None,
            items: Vec::new(),
        }),
        Some(keys) => Some(explicit_metadata(&api.store, enc, node, keys, at).map_err(unread)?),
    };
    let (fungibles, non_fungibles) = if let Some(held) = non_fungibles {
        let (f, n) = resources(api, codec, (node, &address), (state, current), asked, held)?;
        (Some(f), Some(n))
    } else if pre_allocated {
        (Some(empty_collection()), Some(empty_collection()))
    } else {
        (None, None)
    };
    let ancestor_identities = if asked.ancestors && !pre_allocated {
        match ancestors(&api.store, node).map_err(unread)? {
            Some((parent, owner, global)) => {
                let encode = |n: NodeId| {
                    enc.encode(n.as_bytes())
                        .map_err(|_| internal("an address does not encode"))
                };
                Some(AncestorIdentities {
                    parent_address: encode(parent)?,
                    owner_address: encode(owner)?,
                    global_address: encode(global)?,
                })
            }
            None => None,
        }
    } else {
        None
    };
    let details = if pre_allocated {
        Some(
            pre_allocated_details(node, enc)
                .ok_or_else(|| internal("the pre-allocated entity's details do not encode"))?,
        )
    } else if node.is_global() {
        entity_details(&api.store, enc, node, at, asked.details).map_err(unread)?
    } else {
        vault_details(&api.store, enc, node, at, ids_share).map_err(|e| match e {
            VaultDetailsError::IdsChanged => not_readable(at),
            VaultDetailsError::Unread(e) => unread(e),
        })?
    };
    Ok(StateEntityDetailsItem {
        address,
        fungible_resources: fungibles,
        non_fungible_resources: non_fungibles,
        ancestor_identities,
        metadata: EntityMetadataCollection {
            total_count,
            next_cursor,
            items,
        },
        explicit_metadata: explicit,
        details,
    })
}

/// The details of up to 20 entities at a version.
pub(super) async fn details(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value = parse_body::<shapes::StateEntityDetailsRequest>(&body, &api.network)?;
    let at_version = parse_at_version(&value)?;
    let nodes = parse_addresses(&value, "addresses", &api);
    let explicit = parse_explicit(&value)?;
    let per_vault = parse_level(&value);
    let asked = Asked {
        per_vault,
        include_ids: opt_in(&value, "non_fungible_include_nfids"),
        ancestors: opt_in(&value, "ancestor_identities"),
        explicit,
        details: DetailsOptIns {
            royalty_config: opt_in(&value, "component_royalty_config"),
            royalty_vault_balance: opt_in(&value, "component_royalty_vault_balance"),
            package_royalty_vault_balance: opt_in(&value, "package_royalty_vault_balance"),
            dapp_two_way_links: opt_in(&value, "dapp_two_way_links"),
            native_resource_details: opt_in(&value, "native_resource_details"),
        },
    };
    blocking(api, move |api| -> Answer {
        let Pinned { state, current } = pinned(api, at_version, &[])?;
        let enc = api.encoder();
        let dec = AddressBech32Decoder::new(api.network);
        let found = entities(api, &enc, &nodes, state.state_version)?;
        let versions = (&state, &current);
        let (pages, share) = non_fungibles(api, &enc, &found, versions, &asked)?;
        // As in the Gateway, every entity of the answer takes a share, read or not.
        let metadata_share = read_share(found.len());
        let mut items = Vec::with_capacity(found.len());
        for (entity, held) in found.into_iter().zip(pages) {
            let read = (held, share);
            items.push(item(
                api,
                (&enc, &dec),
                entity,
                versions,
                &asked,
                read,
                metadata_share,
            )?);
        }
        let page = StateEntityDetailsResponse {
            ledger_state: state,
            items,
        };
        ok_page(page)
    })
    .await
}
