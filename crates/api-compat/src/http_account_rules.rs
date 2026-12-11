//! `/state/account/page/resource-preferences` and `/state/account/page/authorized-depositors`'
//! handlers: each request checked as the Gateway's validators check it
//! (`StateAccountResourcePreferencesPageRequestValidator`,
//! `StateAccountAuthorizedDepositorsPageRequestValidator`), the account looked up as its
//! `GetEntity<GlobalAccountEntity>` does, then read with [`crate::account_rules`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use radix_common::address::AddressBech32Encoder;
use radixd_ingest::is_account;
use serde::Serialize;

use super::kv::state_for_entities;
use super::{
    AddressField, ApiState, bad_cursor, blocking, entity_not_found, internal, invalid_entity,
    parse_address, parse_body, parse_limit, parse_paging, resolve_at,
};
use crate::account_rules::{Rule, Rules, depositor_item, preference_item, read_offset, rules_page};
use crate::metadata::{Lookup, lookup};
use crate::nf_data::DataError;
use crate::shapes;

const ACCOUNT_ADDRESS: AddressField = ("account_address", "AccountAddress", "Account Address");

/// An account's resource preferences, last written first, a page at a time.
pub(super) async fn resource_preferences(
    State(api): State<Arc<ApiState>>,
    body: Bytes,
) -> Response {
    match parse_body::<shapes::StateAccountResourcePreferencesPageRequest>(&body, &api.network) {
        Ok(value) => rules_route(api, &value, Rules::ResourcePreferences, preference_item).await,
        Err(refusal) => refusal,
    }
}

/// An account's authorized depositors, last written first, a page at a time.
pub(super) async fn authorized_depositors(
    State(api): State<Arc<ApiState>>,
    body: Bytes,
) -> Response {
    match parse_body::<shapes::StateAccountAuthorizedDepositorsPageRequest>(&body, &api.network) {
        Ok(value) => rules_route(api, &value, Rules::AuthorizedDepositors, depositor_item).await,
        Err(refusal) => refusal,
    }
}

async fn rules_route<T: Serialize + Send + 'static>(
    api: Arc<ApiState>,
    value: &serde_json::Value,
    rules: Rules,
    item: fn(&AddressBech32Encoder, &Rule) -> Result<T, DataError>,
) -> Response {
    let (account, address) = match parse_address(value, ACCOUNT_ADDRESS, &api.network) {
        Ok(parsed) => parsed,
        Err(refusal) => return refusal,
    };
    let limit = match parse_limit(value) {
        Ok(limit) => i32::try_from(limit).unwrap_or(i32::MAX),
        Err(refusal) => return refusal,
    };
    let (cursor, at_version) = match parse_paging(value) {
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
        let state = match state_for_entities(&api, at_version, &[(&account, &address)]) {
            Ok(state) => state,
            Err(refusal) => return refusal,
        };
        let held = match lookup(&api.store, &account, state.state_version) {
            Ok(Lookup::Exists) => Some(&account),
            Ok(Lookup::PreAllocated) => None,
            Ok(Lookup::NotFound) => return entity_not_found(&address),
            Err(_) => return internal("the index does not read"),
        };
        // Found, but not an account (a pre-allocated identity among them).
        if !is_account(&account) {
            return invalid_entity(&address);
        }
        let enc = AddressBech32Encoder::new(&api.network);
        match rules_page(
            &api.store,
            (rules, held),
            address,
            state,
            (offset, limit),
            |rule| item(&enc, rule),
        ) {
            Ok(page) => (StatusCode::OK, axum::Json(page)).into_response(),
            Err(_) => internal("the index does not read"),
        }
    })
    .await
}
