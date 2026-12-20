//! `/state/account/page/resource-preferences` and `/state/account/page/authorized-depositors`'
//! handlers: each request checked as the Gateway's validators check it
//! (`StateAccountResourcePreferencesPageRequestValidator`,
//! `StateAccountAuthorizedDepositorsPageRequestValidator`), the account looked up as its
//! `GetEntity<GlobalAccountEntity>` does, then read with [`crate::account_rules`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use radix_common::address::AddressBech32Encoder;
use radixd_ingest::is_account;
use serde::Serialize;

use super::kv::state_for_entities;
use crate::account_rules::{Rule, Rules, depositor_item, preference_item, rules_page};
use crate::http::ApiState;
use crate::http::entity_routes::parse_limit;
use crate::http::errors::{entity_not_found, internal, invalid_entity};
use crate::http::parse::{AddressField, parse_address, parse_body, parse_paging, resolve_at};
use crate::http::reads::{Answer, bad_cursor, blocking};
use crate::metadata::{Lookup, lookup};
use crate::nf_data::DataError;
use crate::paging::read_offset;
use crate::shapes;

const ACCOUNT_ADDRESS: AddressField = ("account_address", "AccountAddress", "Account Address");

/// An account's resource preferences, last written first, a page at a time.
pub(super) async fn resource_preferences(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value =
        parse_body::<shapes::StateAccountResourcePreferencesPageRequest>(&body, &api.network)?;
    rules_route(api, &value, Rules::ResourcePreferences, preference_item).await
}

/// An account's authorized depositors, last written first, a page at a time.
pub(super) async fn authorized_depositors(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let value =
        parse_body::<shapes::StateAccountAuthorizedDepositorsPageRequest>(&body, &api.network)?;
    rules_route(api, &value, Rules::AuthorizedDepositors, depositor_item).await
}

async fn rules_route<T: Serialize + Send + 'static>(
    api: Arc<ApiState>,
    value: &serde_json::Value,
    rules: Rules,
    item: fn(&AddressBech32Encoder, &Rule) -> Result<T, DataError>,
) -> Answer {
    let (account, address) = parse_address(value, ACCOUNT_ADDRESS, &api.network)?;
    let limit = i32::try_from(parse_limit(value)).unwrap_or(i32::MAX);
    let (cursor, at_version) = parse_paging(value)?;
    let Some(offset) = read_offset(cursor.as_deref()) else {
        return Err(bad_cursor());
    };
    blocking(move || -> Answer {
        let at_version = resolve_at(&api, at_version)?;
        let state = state_for_entities(&api, at_version, &[(&account, &address)])?;
        let held = match lookup(&api.store, &account, state.state_version) {
            Ok(Lookup::Exists) => Some(&account),
            Ok(Lookup::PreAllocated) => None,
            Ok(Lookup::NotFound) => return Err(entity_not_found(&address)),
            Err(_) => return Err(internal("the index does not read")),
        };
        // Found, but not an account (a pre-allocated identity among them).
        if !is_account(&account) {
            return Err(invalid_entity(&address));
        }
        let enc = AddressBech32Encoder::new(&api.network);
        let page = rules_page(
            &api.store,
            (rules, held),
            address,
            state,
            (offset, limit),
            |rule| item(&enc, rule),
        )
        .map_err(|_| internal("the index does not read"))?;
        Ok((StatusCode::OK, axum::Json(page)).into_response())
    })
    .await
}
