//! `/state/account-locker/page/vaults` and `/state/account-lockers/touched-at`' handlers:
//! each request checked as the Gateway's validators check it
//! (`StateAccountLockerPageVaultsRequestValidator`,
//! `StateAccountLockersTouchedAtRequestValidator`), its entities looked up as its
//! `EntityQuerier` does, then read with [`crate::lockers`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::AddressBech32Encoder;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::Store;
use radixd_ingest::is_account;
use serde::Serialize;
use serde_json::Value;

use super::kv::state_for_entities;
use super::{
    AddressField, ApiState, bad_cursor, blocking, decode_address, entity_not_found, internal,
    invalid, invalid_entity, not_readable, one, parse_address, parse_at_version, parse_body,
    parse_limit, parse_paging, resolve_at, trace_id,
};
use crate::lockers::{
    TouchedAtItem, TouchedAtPage, VaultItem, VaultsPage, balance_at, bound_cursor,
    definition_order, definitions, entry_defined, entry_defined_at, last_touch, pair, read_bound,
};
use crate::metadata::{Lookup, lookup};
use crate::shapes;

const LOCKER_ADDRESS: AddressField = ("locker_address", "LockerAddress", "Locker Address");
const ACCOUNT_ADDRESS: AddressField = ("account_address", "AccountAddress", "Account Address");

/// An entry's vaults, newest first, a page at a time.
pub(super) async fn vaults(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateAccountLockerPageVaultsRequest>(&body, &api.network)
    {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let (locker, locker_address) = match parse_address(&value, LOCKER_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let (account, account_address) = match parse_address(&value, ACCOUNT_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let limit = match parse_limit(&value) {
        Ok(limit) => limit,
        Err(refusal) => return refusal,
    };
    let (cursor, at_version) = match parse_paging(&value) {
        Ok(paging) => paging,
        Err(refusal) => return refusal,
    };
    let Some(bound) = read_bound(cursor.as_deref()) else {
        return bad_cursor();
    };
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let entities = [
            (&locker, locker_address.as_str()),
            (&account, account_address.as_str()),
        ];
        let state = match state_for_entities(&api, at_version, &entities) {
            Ok(state) => state,
            Err(refusal) => return refusal,
        };
        let v = state.state_version;
        // GetEntity<GlobalAccountLockerEntity>, then GetEntity<GlobalAccountEntity>.
        if let Err(refusal) = typed_entity(&api.store, (&locker, &locker_address), v, |n| {
            n.entity_type() == Some(EntityType::GlobalAccountLocker)
        }) {
            return refusal;
        }
        if let Err(refusal) = typed_entity(&api.store, (&account, &account_address), v, is_account)
        {
            return refusal;
        }
        let key = pair(&locker, &account);
        match entry_defined(&api.store, &key, v) {
            Ok(true) => {}
            Ok(false) => return locker_not_found(&locker_address, &account_address),
            Err(_) => return internal("the index does not read"),
        }
        let Ok(found) = definitions(&api.store, &key, v, bound, limit.saturating_add(1)) else {
            return internal("the index does not read");
        };
        let enc = AddressBech32Encoder::new(&api.network);
        let encode = |n: &NodeId| enc.encode(n.as_bytes()).ok();
        let mut items = Vec::new();
        for d in found.iter().take(limit) {
            let then = match balance_at(&api.store, &d.vault, v) {
                Ok(Some(then)) => then,
                Ok(None) => {
                    return invalid(one("AtLedgerState", not_readable(v, &state)));
                }
                Err(_) => return internal("the index does not read"),
            };
            let (Some(resource_address), Some(vault_address)) =
                (encode(&d.resource), encode(&d.vault))
            else {
                return internal("an address does not encode");
            };
            let (amount, last_updated_at_state_version) = then;
            items.push(match d.resource.entity_type() {
                Some(EntityType::GlobalNonFungibleResourceManager) => {
                    let Ok(total_count) = amount.to_string().parse::<i64>() else {
                        return internal("a non-fungible vault's count is not whole");
                    };
                    VaultItem::NonFungible {
                        total_count,
                        resource_address,
                        vault_address,
                        last_updated_at_state_version,
                    }
                }
                _ => VaultItem::Fungible {
                    amount: amount.to_string(),
                    resource_address,
                    vault_address,
                    last_updated_at_state_version,
                },
            });
        }
        let next_cursor = (found.len() > limit)
            .then(|| found.last().map(bound_cursor))
            .flatten();
        let (Some(locker_address), Some(account_address)) = (encode(&locker), encode(&account))
        else {
            return internal("an address does not encode");
        };
        let page = VaultsPage {
            ledger_state: state,
            next_cursor,
            items,
            locker_address,
            account_address,
        };
        (StatusCode::OK, axum::Json(page)).into_response()
    })
    .await
}

/// Each (locker, account) asked whose entry was touched by the version, with its last touch.
pub(super) async fn touched_at(State(api): State<Arc<ApiState>>, body: Bytes) -> Response {
    let value = match parse_body::<shapes::StateAccountLockersTouchedAtRequest>(&body, &api.network)
    {
        Ok(value) => value,
        Err(refusal) => return refusal,
    };
    let at_version = match parse_at_version(&value) {
        Ok(at) => at,
        Err(refusal) => return refusal,
    };
    let mut asked = Vec::new();
    for (i, item) in value
        .get("account_lockers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let mut one_pair = Vec::with_capacity(2);
        for (json, path) in [
            ("locker_address", "LockerAddress"),
            ("account_address", "AccountAddress"),
        ] {
            let path = format!("AccountLockers[{i}].{path}");
            let Some(address) = item.get(json).and_then(Value::as_str) else {
                return invalid(one(&path, "must not be empty"));
            };
            match decode_address(address, &api.network) {
                Some(node) => one_pair.push((node, address.to_owned())),
                None => return entity_not_found(address),
            }
        }
        asked.push(one_pair);
    }
    blocking(move || {
        let at_version = match resolve_at(&api, at_version) {
            Ok(at) => at,
            Err(refusal) => return refusal,
        };
        let entities: Vec<(&NodeId, &str)> = asked
            .iter()
            .flatten()
            .map(|(node, address)| (node, address.as_str()))
            .collect();
        let state = match state_for_entities(&api, at_version, &entities) {
            Ok(state) => state,
            Err(refusal) => return refusal,
        };
        let v = state.state_version;
        // GetEntities: an address the index holds no entity for (nor pre-allocated) is
        // refused, the first in the request's order; no entity type is checked.
        for (node, address) in asked.iter().flatten() {
            match lookup(&api.store, node, v) {
                Ok(Lookup::Exists | Lookup::PreAllocated) => {}
                Ok(Lookup::NotFound) => return entity_not_found(address),
                Err(_) => return internal("the index does not read"),
            }
        }
        let enc = AddressBech32Encoder::new(&api.network);
        let mut items = Vec::new();
        for one_pair in &asked {
            let [(locker, _), (account, _)] = one_pair.as_slice() else {
                return internal("a locker pair is not whole");
            };
            let key = pair(locker, account);
            let defined = match entry_defined_at(&api.store, &key) {
                Ok(Some(defined)) if defined <= v => defined,
                Ok(_) => continue,
                Err(_) => return internal("the index does not read"),
            };
            let Some(last_touched_at_state_version) = (match last_touch(&api.store, &key, v) {
                Ok(touched) => touched,
                Err(_) => return internal("the index does not read"),
            }) else {
                continue;
            };
            let (Ok(locker_address), Ok(account_address)) = (
                enc.encode(locker.as_bytes()),
                enc.encode(account.as_bytes()),
            ) else {
                return internal("an address does not encode");
            };
            items.push((
                definition_order(defined, locker, account),
                TouchedAtItem {
                    locker_address,
                    account_address,
                    last_touched_at_state_version,
                },
            ));
        }
        // The Gateway's rows come in its definitions' order, not the request's.
        items.sort_by_key(|(order, _)| *order);
        let items = items.into_iter().map(|(_, item)| item).collect();
        let page = TouchedAtPage {
            ledger_state: state,
            items,
        };
        (StatusCode::OK, axum::Json(page)).into_response()
    })
    .await
}

/// `GetEntity<T>`: an entity the index holds at `version`, or a pre-allocated one, of the kind
/// `is_kind` accepts; else `EntityNotFound` or `InvalidEntity`.
fn typed_entity(
    store: &Store,
    (node, address): (&NodeId, &str),
    version: u64,
    is_kind: impl Fn(&NodeId) -> bool,
) -> Result<(), Response> {
    match lookup(store, node, version) {
        Ok(Lookup::Exists | Lookup::PreAllocated) if is_kind(node) => Ok(()),
        Ok(Lookup::Exists | Lookup::PreAllocated) => Err(invalid_entity(address)),
        Ok(Lookup::NotFound) => Err(entity_not_found(address)),
        Err(_) => Err(internal("the index does not read")),
    }
}

/// The Gateway's `AccountLockerNotFoundException`.
fn locker_not_found(locker_address: &str, account_address: &str) -> Response {
    #[derive(Serialize)]
    struct Details<'a> {
        locker_address: &'a str,
        account_address: &'a str,
        #[serde(rename = "type")]
        kind: &'static str,
    }
    #[derive(Serialize)]
    struct Body<'a> {
        message: &'static str,
        code: u16,
        details: Details<'a>,
        trace_id: String,
    }
    let body = Body {
        message: "Account locker not found",
        code: 404,
        details: Details {
            locker_address,
            account_address,
            kind: "AccountLockerNotFoundError",
        },
        trace_id: trace_id(),
    };
    (StatusCode::NOT_FOUND, axum::Json(body)).into_response()
}

#[cfg(test)]
#[path = "http_lockers_tests.rs"]
mod tests;
