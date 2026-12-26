//! `/state/entity/details`: each global entity's `details`, read from the substates the index
//! keeps (`Table::Substate`) as they stood at the asked version, and written as the Gateway's
//! `EntityStateQuerier.EntityDetails` writes them.
//!
//! - every entity: its role assignments (`RoleAssignmentsMapper`): the owner role, then the
//!   blueprint auth template's main roles and the attached native modules' roles, each with the
//!   rule set for it (`Explicit`) or left to the owner.
//! - a component: its blueprint, its state (the Core API's JSON for the account, validator and
//!   pool blueprints; programmatic JSON of a Scrypto component's state with its blueprint's
//!   schema), its royalty config and royalty vault's balance.
//! - a package: the first of its codes, blueprints and schemas, and its royalty vault's balance.
//! - a resource: its divisibility or id type and data's mutable fields, its supply, and what it
//!   is to the network (XRD, a system badge, the units of a pool or a validator…).
//! - any of them: its two-way dApp links.
//!
//! Left out (the index does not hold them yet): a fungible resource's total minted and burned
//! (the Gateway counts mint and burn events since genesis; a seeded index has no receipts that
//! old), and the access controller's state.

use radix_common::address::AddressBech32Encoder;
use radix_common::math::{CheckedSub, Decimal};
use radix_common::prelude::IndexMap;
use radix_common::prelude::{NodeId, NonFungibleIdType, ScryptoSbor};
use radix_common::types::EntityType;
use radix_engine_interface::types::ObjectInfo;
use radixd_index_store::View;
use radixd_ingest::object_info;
use serde_json::{Value, json};

use crate::minted::minted_count;
use crate::nf_data::{DataError, id_type_name};
use crate::substates::{field, substate_at};
use crate::supply::{put_supply, supply_at};
use component::component_details;
use dapp_links::DappLinks;
use native_resources::native_resource_details;
use package::package_details;
use vaults::royalty_balance;

mod component;
mod dapp_links;
mod named;
mod native_resources;
mod package;
mod roles;
mod state_json;
pub(crate) mod validator;
mod vaults;
pub(crate) use roles::role_assignments;
pub(crate) use vaults::royalty_vault;

const TYPE_INFO: u8 = 0;

const ROYALTY_FIELDS: u8 = 3;

const ROYALTY_CONFIG: u8 = 4;

const OWNER_ROLE: u8 = 5;

const ROLE_RULES: u8 = 6;

pub(crate) const MAIN_FIELDS: u8 = 64;

const BLUEPRINT_DEFINITIONS: u8 = 65;

const AUTH_TEMPLATES: u8 = 68;

/// What the asked opt-ins add to an entity's details.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DetailsOptIns {
    pub royalty_config: bool,
    pub royalty_vault_balance: bool,
    pub package_royalty_vault_balance: bool,
    pub dapp_two_way_links: bool,
    pub native_resource_details: bool,
}

pub(crate) fn encode(enc: &AddressBech32Encoder, node: &NodeId) -> Result<String, DataError> {
    enc.encode(node.as_bytes())
        .map_err(|_| DataError::Malformed)
}

/// The entity's info at `at`; `None` when the index holds no `TypeInfo` for it then.
///
/// # Errors
/// [`DataError`].
pub(crate) fn entity_info(
    store: &View<'_>,
    node: &NodeId,
    at: u64,
) -> Result<Option<ObjectInfo>, DataError> {
    Ok(substate_at(store, node, TYPE_INFO, &[0], at)?.and_then(|row| object_info(&row)))
}

/// An account's own substate at `at`.
///
/// # Errors
/// [`DataError`].
pub(crate) fn account_substate(
    store: &View<'_>,
    account: &NodeId,
    at: u64,
) -> Result<Option<Vec<u8>>, DataError> {
    substate_at(store, account, MAIN_FIELDS, &[0], at)
}

/// The details of a global entity at `at`: `None` when the index does not hold its `TypeInfo`
/// then (the consensus manager and transaction tracker, whose substates it does not keep).
///
/// # Errors
/// [`DataError`].
pub(crate) fn entity_details(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    node: &NodeId,
    at: u64,
    opt_ins: DetailsOptIns,
) -> Result<Option<Value>, DataError> {
    let Some(info) = entity_info(store, node, at)? else {
        return Ok(None);
    };
    let roles = role_assignments(store, enc, node, &info, at)?;
    let mut details = match node.entity_type() {
        Some(EntityType::GlobalFungibleResourceManager) => fungible_details(store, node, at)?,
        Some(EntityType::GlobalNonFungibleResourceManager) => {
            non_fungible_details(store, node, at)?
        }
        Some(EntityType::GlobalPackage) => {
            let mut details = package_details(store, enc, node, at)?;
            if opt_ins.package_royalty_vault_balance {
                royalty_balance(store, node, at, &mut details)?;
            }
            details
        }
        _ => component_details(store, enc, node, &info, at, opt_ins)?,
    };
    if let Some(roles) = roles {
        details["role_assignments"] = roles;
    }
    if opt_ins.native_resource_details
        && node.is_global_resource_manager()
        && let Some(native) = native_resource_details(store, enc, node, at)?
    {
        details["native_resource_details"] = native;
    }
    if opt_ins.dapp_two_way_links {
        let blueprint = &info.blueprint_info.blueprint_id;
        DappLinks::new(store, at).put(enc, node, blueprint, &mut details)?;
    }
    Ok(Some(details))
}

fn fungible_details(store: &View<'_>, node: &NodeId, at: u64) -> Result<Value, DataError> {
    let mut details = json!({"type": "FungibleResource"});
    if let Some(row) = substate_at(store, node, MAIN_FIELDS, &[0], at)? {
        let divisibility: u8 = field(&row).ok_or(DataError::Malformed)?;
        details["divisibility"] = json!(divisibility);
    }
    if let Some(supply) = supply_at(store, node, at)? {
        put_supply(&mut details, supply)?;
    } else if let Some(row) = substate_at(store, node, MAIN_FIELDS, &[1], at)? {
        let supply: Decimal = field(&row).ok_or(DataError::Malformed)?;
        details["total_supply"] = json!(supply.to_string());
    }
    Ok(details)
}

/// `NonFungibleResourceManagerMutableFieldsV1`.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct MutableFields {
    mutable_field_index: IndexMap<String, u64>,
}

fn non_fungible_details(store: &View<'_>, node: &NodeId, at: u64) -> Result<Value, DataError> {
    let mut details = json!({"type": "NonFungibleResource"});
    if let Some(row) = substate_at(store, node, MAIN_FIELDS, &[0], at)? {
        let kind: NonFungibleIdType = field(&row).ok_or(DataError::Malformed)?;
        details["non_fungible_id_type"] = json!(id_type_name(kind));
    }
    if let Some(row) = substate_at(store, node, MAIN_FIELDS, &[1], at)? {
        let fields: MutableFields = field(&row).ok_or(DataError::Malformed)?;
        details["non_fungible_data_mutable_fields"] =
            json!(fields.mutable_field_index.keys().collect::<Vec<_>>());
    }
    if let Some(supply) = supply_at(store, node, at)? {
        put_supply(&mut details, supply)?;
        return Ok(details);
    }
    let minted = minted_count(store, node, at).map_err(|_| DataError::Malformed)?;
    details["total_minted"] = json!(minted.to_string());
    if let Some(row) = substate_at(store, node, MAIN_FIELDS, &[2], at)? {
        let supply: Decimal = field(&row).ok_or(DataError::Malformed)?;
        details["total_supply"] = json!(supply.to_string());
        if let Some(burned) = Decimal::from(minted).checked_sub(supply) {
            details["total_burned"] = json!(burned.to_string());
        }
    }
    Ok(details)
}

#[cfg(test)]
#[path = "details_state_tests.rs"]
mod tests;
