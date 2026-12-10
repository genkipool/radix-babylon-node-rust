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
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::data::scrypto::scrypto_encode;
use radix_common::types::{EntityType, NodeId};
use serde_json::Value;

use super::kv::state_for;
use super::{
    ApiState, ValidationError, blocking, decode_address, internal, invalid, one, parse_at_version,
    parse_body, parse_level, resolve_at, rows_at,
};
use crate::details::{ancestors, explicit_metadata, pre_allocated_details};
use crate::details_state::{DetailsOptIns, entity_details};
use crate::fungibles::{FungiblesRequest, PAGE_SIZE, page_from_rows};
use crate::ledger::ledger_state;
use crate::metadata::{Lookup, lookup, metadata_page, pre_allocated_page};
use crate::model::{
    AncestorIdentities, EntityMetadataCollection, LedgerState, ResourcesCollection,
    StateEntityDetailsItem, StateEntityDetailsResponse,
};
use crate::non_fungibles::{NonFungiblesRequest, non_fungibles_page};
use crate::shapes;

/// The Gateway's `StateEntityDetailsMaxPageSize` and `ExplicitMetadataMaxItems`.
const MAX_ADDRESSES: usize = 20;
const MAX_EXPLICIT_KEYS: usize = 20;
/// The longest explicit metadata key, in characters.
const MAX_KEY_LENGTH: usize = 100;

/// Explicit metadata keys: (name, its SBOR), each once in the order asked.
pub(super) type Keys = Vec<(String, Vec<u8>)>;

/// What the request asks for besides the addresses.
#[derive(Debug, Clone)]
struct Asked {
    per_vault: bool,
    include_ids: bool,
    ancestors: bool,
    /// The explicit metadata keys, each once in the order asked: (name, its SBOR). `None`
    /// when none is asked (the Gateway then leaves `explicit_metadata` out).
    explicit: Option<Keys>,
    details: DetailsOptIns,
}

/// `addresses`: 1 to 20, each a valid address of this network.
fn parse_addresses(value: &Value, api: &ApiState) -> Result<Vec<NodeId>, Response> {
    let empty = || invalid(one("Addresses", "'Addresses' must not be empty."));
    let Some(list) = value.get("addresses").and_then(Value::as_array) else {
        return Err(empty());
    };
    if list.is_empty() {
        return Err(empty());
    }
    if list.len() > MAX_ADDRESSES {
        return Err(invalid(one(
            "Addresses.Count",
            format!("'Addresses Count' must be less than or equal to '{MAX_ADDRESSES}'."),
        )));
    }
    let mut errors = Vec::new();
    let mut nodes = Vec::new();
    for (i, address) in list.iter().enumerate() {
        let path = format!("Addresses[{i}]");
        match address.as_str() {
            None => errors.push(ValidationError {
                path,
                errors: vec!["'Addresses' must not be empty.".into()],
            }),
            Some(text) => nodes.push(decode_address(text, &path, &api.network)?),
        }
    }
    if errors.is_empty() {
        Ok(nodes)
    } else {
        Err(invalid(errors))
    }
}

fn opt_in(value: &Value, name: &str) -> bool {
    value
        .get("opt_ins")
        .and_then(|o| o.get(name))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `opt_ins.explicit_metadata`: at most 20 keys, none blank nor over 100 characters.
pub(super) fn parse_explicit(value: &Value) -> Result<Option<Keys>, Response> {
    let Some(keys) = value
        .get("opt_ins")
        .and_then(|o| o.get("explicit_metadata"))
        .and_then(Value::as_array)
    else {
        return Ok(None);
    };
    if keys.len() > MAX_EXPLICIT_KEYS {
        return Err(invalid(one(
            "OptIns.ExplicitMetadata",
            format!("Maximum {MAX_EXPLICIT_KEYS} explicit metadata properties are allowed."),
        )));
    }
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        let path = format!("OptIns.ExplicitMetadata[{i}]");
        let text = key.as_str().unwrap_or_default();
        if text.trim().is_empty() {
            errors.push(ValidationError {
                path,
                errors: vec!["'Explicit Metadata' must not be empty.".into()],
            });
            continue;
        }
        let length = text.encode_utf16().count();
        if length > MAX_KEY_LENGTH {
            errors.push(ValidationError {
                path,
                errors: vec![format!(
                    "The length of 'Explicit Metadata' must be {MAX_KEY_LENGTH} characters or \
                     fewer. You entered {length} characters."
                )],
            });
            continue;
        }
        if seen.insert(text.to_owned()) {
            let sbor = scrypto_encode(&text.to_owned())
                .map_err(|_| internal("a metadata key does not encode"))?;
            out.push((text.to_owned(), sbor));
        }
    }
    if !errors.is_empty() {
        return Err(invalid(errors));
    }
    Ok(if keys.is_empty() { None } else { Some(out) })
}

/// The answer's entities: those the ledger holds at `at` in address order, then the
/// pre-allocated ones not on it in the order asked; each once.
fn entities(
    api: &ApiState,
    enc: &AddressBech32Encoder,
    nodes: &[NodeId],
    at: u64,
) -> Result<Vec<(NodeId, String, bool)>, Response> {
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
        match lookup(&api.store, node, at) {
            Ok(Lookup::Exists) => held.push((*node, address, false)),
            Ok(Lookup::PreAllocated) => pre_allocated.push((*node, address, true)),
            Ok(Lookup::NotFound) => {}
            Err(_) => return Err(internal("the index does not read")),
        }
    }
    held.sort_by(|a, b| a.1.cmp(&b.1));
    held.extend(pre_allocated);
    Ok(held)
}

/// The explicit metadata of the resource each item names (its `resource_address`).
pub(super) fn with_resource_metadata(
    api: &ApiState,
    (enc, dec): (&AddressBech32Encoder, &AddressBech32Decoder),
    items: Vec<Value>,
    keys: Option<&Keys>,
    at: u64,
) -> Result<Vec<Value>, Response> {
    let Some(keys) = keys else {
        return Ok(items);
    };
    items
        .into_iter()
        .map(|mut item| {
            let resource = item
                .get("resource_address")
                .and_then(Value::as_str)
                .and_then(|a| dec.validate_and_decode(a).ok())
                .and_then(|(_, bytes)| bytes.try_into().ok().map(NodeId))
                .ok_or_else(|| internal("a resource address does not decode"))?;
            let found = explicit_metadata(&api.store, enc, &resource, keys, at)
                .map_err(|_| internal("the index does not read"))?;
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

/// The entity's fungible and non-fungible resources at `state`.
fn resources(
    api: &ApiState,
    (enc, dec): (&AddressBech32Encoder, &AddressBech32Decoder),
    (node, address): (&NodeId, &str),
    (state, current): (&LedgerState, &LedgerState),
    asked: &Asked,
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
    let page = page_from_rows(rows, enc, state.clone(), &request)
        .map_err(|_| internal("the index does not read"))?;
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
    let rows = rows_at(
        api,
        node,
        (
            EntityType::InternalNonFungibleVault,
            asked.per_vault && asked.include_ids,
        ),
        at,
        current,
    )?;
    let request = NonFungiblesRequest {
        address,
        per_vault: asked.per_vault,
        include_ids: asked.include_ids,
        cursor: None,
    };
    let page = non_fungibles_page(&api.store, rows, enc, state.clone(), &request)
        .map_err(|_| internal("the index does not read"))?;
    let non_fungibles = ResourcesCollection {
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
    Ok((fungibles, non_fungibles))
}

fn empty_collection() -> ResourcesCollection {
    ResourcesCollection {
        total_count: 0,
        next_cursor: None,
        items: Vec::new(),
    }
}

/// One entity's item at `state`.
fn item(
    api: &ApiState,
    codec: (&AddressBech32Encoder, &AddressBech32Decoder),
    (node, address, pre_allocated): (&NodeId, String, bool),
    (state, current): (&LedgerState, &LedgerState),
    asked: &Asked,
) -> Result<StateEntityDetailsItem, Response> {
    let (enc, _) = codec;
    let at = state.state_version;
    let (total_count, items, next_cursor) = if pre_allocated {
        pre_allocated_page(node, enc)
            .ok_or_else(|| internal("the pre-allocated entity's metadata does not encode"))?
    } else {
        metadata_page(&api.store, enc, node, at, (None, PAGE_SIZE))
            .map_err(|_| internal("the index does not read"))?
    };
    let explicit = match &asked.explicit {
        None => None,
        Some(_) if pre_allocated => Some(EntityMetadataCollection {
            total_count: 0,
            next_cursor: None,
            items: Vec::new(),
        }),
        Some(keys) => Some(
            explicit_metadata(&api.store, enc, node, keys, at)
                .map_err(|_| internal("the index does not read"))?,
        ),
    };
    let (fungibles, non_fungibles) =
        if node.entity_type() == Some(EntityType::InternalKeyValueStore) {
            (None, None)
        } else if pre_allocated {
            (Some(empty_collection()), Some(empty_collection()))
        } else {
            let (f, n) = resources(api, codec, (node, &address), (state, current), asked)?;
            (Some(f), Some(n))
        };
    let ancestor_identities = if asked.ancestors && !pre_allocated {
        match ancestors(&api.store, node).map_err(|_| internal("the index does not read"))? {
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
        entity_details(&api.store, enc, node, at, asked.details)
            .map_err(|_| internal("the index does not read"))?
    } else {
        None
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
pub(super) async fn details(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateEntityDetailsRequest>(&body, &api.network) {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let at_version = match parse_at_version(&value) {
        Ok(at) => at,
        Err(refusal) => return refusal,
    };
    let nodes = match parse_addresses(&value, &api) {
        Ok(nodes) => nodes,
        Err(refusal) => return refusal,
    };
    let explicit = match parse_explicit(&value) {
        Ok(keys) => keys,
        Err(refusal) => return refusal,
    };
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
        },
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let state = match state_for(&api, at_version) {
            Ok(state) => state,
            Err(refusal) => return refusal,
        };
        let current = match ledger_state(&api.store, &api.network.logical_name) {
            Ok(Some(current)) => current,
            _ => return internal("the ledger state does not read"),
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let dec = AddressBech32Decoder::new(&api.network);
        let found = match entities(&api, &enc, &nodes, state.state_version) {
            Ok(found) => found,
            Err(refusal) => return refusal,
        };
        let mut items = Vec::with_capacity(found.len());
        for (node, address, pre_allocated) in found {
            match item(
                &api,
                (&enc, &dec),
                (&node, address, pre_allocated),
                (&state, &current),
                &asked,
            ) {
                Ok(item) => items.push(item),
                Err(refusal) => return refusal,
            }
        }
        let answer = StateEntityDetailsResponse {
            ledger_state: state,
            items,
        };
        (StatusCode::OK, axum::Json(answer)).into_response()
    })
    .await
}
