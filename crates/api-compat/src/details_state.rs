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
//! - a resource: its divisibility or id type and data's mutable fields, its supply.
//!
//! Left out (the index does not hold them yet): a fungible resource's total minted and burned
//! (the Gateway counts mint and burn events since genesis; a seeded index has no receipts that
//! old), a package's code, blueprints and schemas, the dApp two-way links and native resource
//! details, and the access controller's state.

use std::collections::{BTreeMap, HashMap};

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::{
    ACCESS_CONTROLLER_PACKAGE, ACCOUNT_PACKAGE, CONSENSUS_MANAGER_PACKAGE, IDENTITY_PACKAGE,
    LOCKER_PACKAGE, METADATA_MODULE_PACKAGE, PACKAGE_PACKAGE, POOL_PACKAGE, RESOURCE_PACKAGE,
    ROLE_ASSIGNMENT_MODULE_PACKAGE, ROYALTY_MODULE_PACKAGE, TRANSACTION_PROCESSOR_PACKAGE,
    TRANSACTION_TRACKER_PACKAGE,
};
use radix_common::crypto::hash;
use radix_common::data::scrypto::model::Own;
use radix_common::data::scrypto::{
    ScryptoCustomValue, ScryptoDecode, ScryptoValue, scrypto_decode, scrypto_encode,
};
use radix_common::math::{CheckedSub, Decimal, I192};
use radix_common::prelude::IndexMap;
use radix_common::prelude::{
    Epoch, NodeId, NonFungibleIdType, ResourceAddress, ScryptoSbor, Secp256k1PublicKey,
};
use radix_common::types::{EntityType, RoyaltyAmount};
use radix_engine_interface::api::{AttachedModuleId, ModuleId};
use radix_engine_interface::blueprints::package::{
    AuthConfig, BlueprintPayloadDef, BlueprintVersionKey, MethodAuthTemplate, RoleSpecification,
};
use radix_engine_interface::blueprints::resource::{AccessRule, ModuleRoleKey, OwnerRoleEntry};
use radix_engine_interface::types::{ObjectInfo, ObjectType};
use radixd_index_store::{Store, Table, decode_vault_balance, substate_key, vault_history_key};
use radixd_ingest::{blueprint_definition, entry_parts, object_info};
use serde_json::{Value, json};

use crate::details::{
    access_rule_json, metadata_module_owner_entries, role_key_json, royalty_module_owner_entries,
};
use crate::minted::minted_count;
use crate::nf_data::{DataError, id_type_name, substitution_schema};
use crate::sbor_json::programmatic_json_named;
use crate::supply::{put_supply, supply_at};

mod roles;
mod state_json;
mod vaults;
pub use roles::role_assignments;
use state_json::*;
pub use vaults::royalty_vault;
use vaults::*;

const TYPE_INFO: u8 = 0;

const ROYALTY_FIELDS: u8 = 3;

const ROYALTY_CONFIG: u8 = 4;

const OWNER_ROLE: u8 = 5;

const ROLE_RULES: u8 = 6;

const MAIN_FIELDS: u8 = 64;

const BLUEPRINT_DEFINITIONS: u8 = 65;

const AUTH_TEMPLATES: u8 = 68;

/// What the asked opt-ins add to a component's details.
#[derive(Debug, Clone, Copy, Default)]
pub struct DetailsOptIns {
    pub royalty_config: bool,
    pub royalty_vault_balance: bool,
    pub package_royalty_vault_balance: bool,
}

/// The substate stored under (`node`, `partition`, `key`) at `at`: `None` when there was none
/// then, or it was deleted.
///
/// # Errors
/// [`DataError`]: the store's, or a malformed row key.
pub fn substate_at(
    store: &Store,
    node: &NodeId,
    partition: u8,
    key: &[u8],
    at: u64,
) -> Result<Option<Vec<u8>>, DataError> {
    let prefix = [node.as_bytes(), &[partition][..], key].concat();
    let probe = substate_key(node.as_bytes(), partition, key, at);
    let Some((row_key, value)) = store.last_at_or_before(Table::Substate, &probe)? else {
        return Ok(None);
    };
    // Keys are SBOR (prefix-free) or one field byte: a row of this key is the prefix and a
    // version, nothing else.
    let ours = row_key
        .strip_prefix(&prefix[..])
        .is_some_and(|v| v.len() == 8);
    Ok((ours && !value.is_empty()).then_some(value))
}

/// A map entry: its key and the substate stored under it.
pub type MapEntry = (Vec<u8>, Vec<u8>);
/// A [`MapEntry`] with the version of its last write.
type DatedEntry = (Vec<u8>, u64, Vec<u8>);

/// A map partition's entries at `at`, each key's last write then (deleted ones left out), in
/// key order.
///
/// # Errors
/// [`DataError`]: the store's, or a malformed row key.
pub fn map_at(
    store: &Store,
    node: &NodeId,
    partition: u8,
    at: u64,
) -> Result<Vec<MapEntry>, DataError> {
    Ok(dated_map_at(store, node, partition, at)?
        .into_iter()
        .map(|(key, _, value)| (key, value))
        .collect())
}

/// [`map_at`] with the version of each key's last write.
fn dated_map_at(
    store: &Store,
    node: &NodeId,
    partition: u8,
    at: u64,
) -> Result<Vec<DatedEntry>, DataError> {
    let prefix = [node.as_bytes(), &[partition][..]].concat();
    let mut out: Vec<DatedEntry> = Vec::new();
    for (row_key, value) in store.scan_prefix(Table::Substate, &prefix)? {
        let rest = &row_key[prefix.len()..];
        let (key, version) = rest
            .split_at_checked(rest.len().checked_sub(8).ok_or(DataError::Malformed)?)
            .ok_or(DataError::Malformed)?;
        let version = u64::from_be_bytes(version.try_into().map_err(|_| DataError::Malformed)?);
        if version > at {
            continue;
        }
        // A key's rows come oldest first: a later one replaces the earlier.
        match out.last_mut() {
            Some((last, written, v)) if last == key => (*written, *v) = (version, value),
            _ => out.push((key.to_vec(), version, value)),
        }
    }
    out.retain(|(_, _, v)| !v.is_empty());
    Ok(out)
}

/// `Enum { _, [inner] }` (a versioned payload) → inner.
fn unversion(value: ScryptoValue) -> Option<ScryptoValue> {
    match value {
        ScryptoValue::Enum { fields, .. } if fields.len() == 1 => fields.into_iter().next(),
        _ => None,
    }
}

fn decode_value<T: ScryptoDecode>(value: &ScryptoValue) -> Option<T> {
    scrypto_decode(&scrypto_encode(value).ok()?).ok()
}

/// A field substate's payload (`FieldSubstate::V1 { payload, lock }`).
fn field_payload(substate: &[u8]) -> Option<ScryptoValue> {
    let ScryptoValue::Tuple { fields } = unversion(scrypto_decode(substate).ok()?)? else {
        return None;
    };
    fields.into_iter().next()
}

/// A versioned field's value.
fn field<T: ScryptoDecode>(substate: &[u8]) -> Option<T> {
    decode_value(&unversion(field_payload(substate)?)?)
}

/// A key-value entry's versioned value; `None` when the entry is empty or not one.
fn entry<T: ScryptoDecode>(substate: &[u8]) -> Option<T> {
    let (payload, _) = entry_parts(substate).ok()?;
    decode_value(&unversion(scrypto_decode(&payload?).ok()?)?)
}

fn encode(enc: &AddressBech32Encoder, node: &NodeId) -> Result<String, DataError> {
    enc.encode(node.as_bytes())
        .map_err(|_| DataError::Malformed)
}

/// The entity's info at `at`; `None` when the index holds no `TypeInfo` for it then.
///
/// # Errors
/// [`DataError`].
pub fn entity_info(store: &Store, node: &NodeId, at: u64) -> Result<Option<ObjectInfo>, DataError> {
    Ok(substate_at(store, node, TYPE_INFO, &[0], at)?.and_then(|row| object_info(&row)))
}

/// The details of a global entity at `at`: `None` when the index does not hold its `TypeInfo`
/// then (the consensus manager and transaction tracker, whose substates it does not keep).
///
/// # Errors
/// [`DataError`].
pub fn entity_details(
    store: &Store,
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
            let mut details = json!({"type": "Package"});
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
    Ok(Some(details))
}

fn fungible_details(store: &Store, node: &NodeId, at: u64) -> Result<Value, DataError> {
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

fn non_fungible_details(store: &Store, node: &NodeId, at: u64) -> Result<Value, DataError> {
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

/// The packages whose blueprints are native: their components' state is not Scrypto SBOR.
const NATIVE_PACKAGES: [radix_common::types::PackageAddress; 13] = [
    PACKAGE_PACKAGE,
    RESOURCE_PACKAGE,
    ACCOUNT_PACKAGE,
    IDENTITY_PACKAGE,
    CONSENSUS_MANAGER_PACKAGE,
    ACCESS_CONTROLLER_PACKAGE,
    POOL_PACKAGE,
    TRANSACTION_PROCESSOR_PACKAGE,
    METADATA_MODULE_PACKAGE,
    ROYALTY_MODULE_PACKAGE,
    ROLE_ASSIGNMENT_MODULE_PACKAGE,
    TRANSACTION_TRACKER_PACKAGE,
    LOCKER_PACKAGE,
];

fn component_details(
    store: &Store,
    enc: &AddressBech32Encoder,
    node: &NodeId,
    info: &ObjectInfo,
    at: u64,
    opt_ins: DetailsOptIns,
) -> Result<Value, DataError> {
    let blueprint = &info.blueprint_info;
    let package = blueprint.blueprint_id.package_address;
    let name = blueprint.blueprint_id.blueprint_name.as_str();
    let version = blueprint.blueprint_version;
    let mut details = json!({
        "type": "Component",
        "package_address": encode(enc, package.as_node_id())?,
        "blueprint_name": name,
        "blueprint_version": format!("{}.{}.{}", version.major, version.minor, version.patch),
    });
    let state = substate_at(store, node, MAIN_FIELDS, &[0], at)?;
    let state = match state {
        None => None,
        Some(row) if NATIVE_PACKAGES.contains(&package) => native_state(enc, package, name, &row)?,
        Some(row) => scrypto_state(store, enc, node, info, &row, at)?,
    };
    if let Some(state) = state {
        details["state"] = state;
    }
    let royalty_module = matches!(&info.object_type, ObjectType::Global { modules }
        if modules.contains_key(&AttachedModuleId::Royalty));
    if opt_ins.royalty_vault_balance && royalty_module {
        royalty_balance(store, node, at, &mut details)?;
    }
    if opt_ins.royalty_config {
        let mut rules = Vec::new();
        // The Gateway puts each rule first as a receipt writes it, so the latest written lead;
        // one receipt writes a node's entries by the hash of each key (which leads its sort
        // key): within a version, by that hash, descending.
        let mut config = dated_map_at(store, node, ROYALTY_CONFIG, at)?;
        config.sort_by_cached_key(|(key, written, _)| std::cmp::Reverse((*written, hash(key).0)));
        for (key, _, value) in config {
            let method: String = scrypto_decode(&key).map_err(|_| DataError::Malformed)?;
            let Some(amount) = entry::<RoyaltyAmount>(&value) else {
                continue;
            };
            let mut rule = json!({"method_name": method});
            match amount {
                RoyaltyAmount::Free => {}
                RoyaltyAmount::Xrd(a) => {
                    rule["royalty_amount"] = json!({"amount": a.to_string(), "unit": "XRD"});
                }
                RoyaltyAmount::Usd(a) => {
                    rule["royalty_amount"] = json!({"amount": a.to_string(), "unit": "USD"});
                }
            }
            rules.push(rule);
        }
        details["royalty_config"] = if rules.is_empty() {
            json!({"is_enabled": false})
        } else {
            json!({"is_enabled": true, "method_rules": rules})
        };
    }
    Ok(details)
}

/// radix-engine's `ValidatorSubstate`, mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct ValidatorState {
    sorted_key: Option<([u8; 2], Vec<u8>)>,
    key: Secp256k1PublicKey,
    is_registered: bool,
    accepts_delegated_stake: bool,
    validator_fee_factor: Decimal,
    validator_fee_change_request: Option<FeeChange>,
    stake_unit_resource: ResourceAddress,
    stake_xrd_vault_id: Own,
    claim_nft: ResourceAddress,
    pending_xrd_withdraw_vault_id: Own,
    locked_owner_stake_unit_vault_id: Own,
    pending_owner_stake_unit_unlock_vault_id: Own,
    pending_owner_stake_unit_withdrawals: BTreeMap<Epoch, Decimal>,
    already_unlocked_owner_stake_unit_amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct FeeChange {
    epoch_effective: Epoch,
    new_fee_factor: Decimal,
}

#[cfg(test)]
#[path = "details_state_tests.rs"]
mod tests;
