//! `/transaction/account-deposit-pre-validation`: whether an account would take each of the asked
//! resources from a `try_deposit`, as the Gateway decides it (`DepositPreValidationQuerier`,
//! `DefaultTransactionHandler.AccountDepositPreValidation`).
//!
//! The Gateway's rules: a badge among the account's authorized depositors opens it to every
//! resource; else a resource's own preference decides; else the account's default rule, where
//! `AllowExisting` takes XRD and the resources the account ever had a vault of. A pre-allocated
//! account not on the ledger takes everything, and its request's addresses are not looked up.
//! Addresses and ids are told apart by their exact text.
//!
//! Not imitated: a resource or badge that is no entity of the ledger is "not found" here, where
//! the Gateway fails with a 500 (docs/OFFICIAL-ISSUES.md, G9).

use std::str::FromStr as _;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radix_common::constants::XRD;
use radix_common::prelude::{NonFungibleGlobalId, NonFungibleLocalId, ResourceAddress};
use radix_common::types::NodeId;
use radix_engine_interface::blueprints::account::{DefaultDepositRule, ResourcePreference};
use radix_engine_interface::blueprints::resource::ResourceOrNonFungible;
use radixd_index_store::{Rows, Table};
use serde::Serialize;
use serde_json::Value;

use crate::account_rules::{
    default_rule, default_rule_name, is_depositor_now, preference_name, preference_now,
};
use crate::details_state::account_substate;
use crate::http::ApiState;
use crate::http::account_rules::{ACCOUNT_ADDRESS, held_account};
use crate::http::at_state::pinned;
use crate::http::errors::{entity_not_found, internal, unread};
use crate::http::parse::{decode_address, parse_address, parse_body};
use crate::http::reads::{Answer, Reading, blocking, ok_page};
use crate::metadata::{Lookup, lookup};
use crate::model::LedgerState;
use crate::newtonsoft::BASE_MARK;
use crate::shapes;

#[derive(Serialize)]
struct Body {
    ledger_state: LedgerState,
    allows_try_deposit_batch: bool,
    resource_specific_behaviour: Vec<Behaviour>,
    deciding_factors: Factors,
}

#[derive(Serialize)]
struct Behaviour {
    resource_address: String,
    allows_try_deposit: bool,
}

#[derive(Serialize)]
struct Factors {
    default_deposit_rule: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_badge_authorized_depositor: Option<bool>,
    resource_specific_details: Vec<Detail>,
}

#[derive(Serialize)]
struct Detail {
    resource_address: String,
    vault_exists: bool,
    is_xrd: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_preference_rule: Option<&'static str>,
}

/// What the account holds about one of the asked resources.
#[derive(Default)]
struct Held {
    vault: bool,
    preference: Option<ResourcePreference>,
}

/// The request's badge: its resource's address, and the id of a non-fungible one.
struct Badge {
    resource: String,
    id: Option<String>,
}

/// `/transaction/account-deposit-pre-validation`.
pub(super) async fn pre_validation(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::AccountDepositPreValidationRequest>(&body, &api.network)?;
    let (account, address) = parse_address(&request, ACCOUNT_ADDRESS, &api.network)?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let resources: Vec<String> = request["resource_addresses"]
        .as_array()
        .into_iter()
        .flatten()
        .map(text)
        .collect();
    let badge = request
        .get("badge")
        .filter(|b| b.is_object() && b.get(BASE_MARK).is_none())
        .map(|b| Badge {
            resource: text(&b["resource_address"]),
            id: b.get("non_fungible_id").map(text),
        });
    blocking(api, move |index| {
        let state = pinned(index, None, &[])?.state;
        let account = held_account(index, (&account, &address), state.state_version)?;
        checked(index, state, account, resources, badge.as_ref())
    })
    .await
}

fn checked(
    index: &Reading<'_>,
    ledger_state: LedgerState,
    account: Option<&NodeId>,
    resources: Vec<String>,
    badge: Option<&Badge>,
) -> Answer {
    let at = ledger_state.state_version;
    let (rule, held, authorized) = match account {
        Some(account) => {
            let nodes = resources
                .iter()
                .map(|address| on_ledger(index, address, at))
                .collect::<Result<Vec<_>, _>>()?;
            let authorized = badge
                .map(|badge| is_authorized(index, account, badge, at))
                .transpose()?;
            let held = nodes
                .into_iter()
                .map(|resource| held_of(index, account, resource))
                .collect::<Result<Vec<_>, _>>()?;
            let substate = account_substate(&index.store, account, at)
                .map_err(unread)?
                .ok_or_else(|| internal("the index holds no state of the account"))?;
            let rule = default_rule(&substate).map_err(unread)?;
            (rule, held, authorized)
        }
        None => (
            DefaultDepositRule::Accept,
            resources.iter().map(|_| Held::default()).collect(),
            badge.map(|_| false),
        ),
    };
    let xrd = index
        .encoder()
        .encode(XRD.as_node_id().as_bytes())
        .map_err(|_| internal("an address does not encode"))?;
    let mut behaviours = Vec::with_capacity(resources.len());
    let mut details = Vec::with_capacity(resources.len());
    for (address, held) in resources.into_iter().zip(held) {
        let is_xrd = address == xrd;
        behaviours.push(Behaviour {
            resource_address: address.clone(),
            allows_try_deposit: authorized == Some(true) || takes(rule, &held, is_xrd),
        });
        details.push(Detail {
            resource_address: address,
            vault_exists: held.vault,
            is_xrd,
            resource_preference_rule: held.preference.map(preference_name),
        });
    }
    ok_page(Body {
        ledger_state,
        allows_try_deposit_batch: behaviours.iter().all(|b| b.allows_try_deposit),
        resource_specific_behaviour: behaviours,
        deciding_factors: Factors {
            default_deposit_rule: default_rule_name(rule),
            is_badge_authorized_depositor: authorized,
            resource_specific_details: details,
        },
    })
}

/// Whether the account takes a resource from anyone.
fn takes(rule: DefaultDepositRule, held: &Held, is_xrd: bool) -> bool {
    match (held.preference, rule) {
        (Some(ResourcePreference::Allowed), _) | (None, DefaultDepositRule::Accept) => true,
        (Some(ResourcePreference::Disallowed), _) | (None, DefaultDepositRule::Reject) => false,
        (None, DefaultDepositRule::AllowExisting) => is_xrd || held.vault,
    }
}

/// The entity an address names, which the ledger must hold at `at`.
fn on_ledger(index: &Reading<'_>, address: &str, at: u64) -> Result<NodeId, Response> {
    let not_found = || entity_not_found(address);
    let node = decode_address(address, index.network).ok_or_else(not_found)?;
    match lookup(&index.store, &node, at).map_err(unread)? {
        Lookup::Exists => Ok(node),
        Lookup::PreAllocated | Lookup::NotFound => Err(not_found()),
    }
}

fn held_of(index: &Reading<'_>, account: &NodeId, resource: NodeId) -> Result<Held, Response> {
    let prefix = [account.as_bytes(), resource.as_bytes()].concat();
    let vault = index
        .store
        .first_at_or_after(Table::EntityVault, &prefix)
        .map_err(unread)?
        .is_some_and(|(key, _)| key.starts_with(&prefix));
    // Another kind of entity has no preference, nor a vault of it.
    let preference = match ResourceAddress::try_from(resource) {
        Ok(resource) => preference_now(&index.store, account, resource).map_err(unread)?,
        Err(_) => None,
    };
    Ok(Held { vault, preference })
}

fn is_authorized(
    index: &Reading<'_>,
    account: &NodeId,
    badge: &Badge,
    at: u64,
) -> Result<bool, Response> {
    let resource = on_ledger(index, &badge.resource, at)?;
    let Ok(resource) = ResourceAddress::try_from(resource) else {
        return Ok(false);
    };
    let badge = match &badge.id {
        None => ResourceOrNonFungible::Resource(resource),
        Some(asked) => match NonFungibleLocalId::from_str(asked) {
            Ok(id) if id.to_string() == *asked => {
                ResourceOrNonFungible::NonFungible(NonFungibleGlobalId::new(resource, id))
            }
            _ => return Ok(false),
        },
    };
    is_depositor_now(&index.store, account, &badge).map_err(unread)
}
