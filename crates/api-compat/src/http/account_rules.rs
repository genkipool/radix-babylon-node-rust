//! `/state/account/page/resource-preferences` and `/state/account/page/authorized-depositors`'
//! handlers: each request checked as the Gateway's validators check it
//! (`StateAccountResourcePreferencesPageRequestValidator`,
//! `StateAccountAuthorizedDepositorsPageRequestValidator`), the account looked up as its
//! `GetEntity<GlobalAccountEntity>` does, then read with [`crate::account_rules`].

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radix_common::address::AddressBech32Encoder;
use radix_common::types::NodeId;
use radixd_ingest::is_account;
use serde::Serialize;

use super::at_state::pinned;
use crate::account_rules::{Rule, Rules, depositor_item, preference_item, rules_page};
use crate::http::ApiState;
use crate::http::entity_routes::parse_limit;
use crate::http::errors::{entity_not_found, invalid_entity, unread};
use crate::http::parse::{AddressField, parse_address, parse_body, parse_paging};
use crate::http::reads::{Answer, Reading, bad_cursor, blocking, ok_page};
use crate::metadata::{Lookup, lookup};
use crate::nf_data::DataError;
use crate::paging::read_offset;
use crate::shapes;

pub(super) const ACCOUNT_ADDRESS: AddressField =
    ("account_address", "AccountAddress", "Account Address");

/// The account at `at` as `GetEntity<GlobalAccountEntity>` finds it: `None` for a pre-allocated
/// one that is not on the ledger.
pub(super) fn held_account<'a>(
    api: &Reading<'_>,
    (account, address): (&'a NodeId, &str),
    at: u64,
) -> Result<Option<&'a NodeId>, Response> {
    let held = match lookup(&api.store, account, at) {
        Ok(Lookup::Exists) => Some(account),
        Ok(Lookup::PreAllocated) => None,
        Ok(Lookup::NotFound) => return Err(entity_not_found(address)),
        Err(e) => return Err(unread(e)),
    };
    // Found, but not an account (a pre-allocated identity among them).
    if !is_account(account) {
        return Err(invalid_entity(address));
    }
    Ok(held)
}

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
    blocking(api, move |api| -> Answer {
        let state = pinned(api, at_version, &[(&account, &address)])?.state;
        let held = held_account(api, (&account, &address), state.state_version)?;
        let enc = api.encoder();
        let page = rules_page(
            &api.store,
            (rules, held),
            address,
            state,
            (offset, limit),
            |rule| item(&enc, rule),
        )
        .map_err(unread)?;
        ok_page(page)
    })
    .await
}
