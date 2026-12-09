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
    let prefix = [node.as_bytes(), &[partition][..]].concat();
    let mut out: Vec<MapEntry> = Vec::new();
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
            Some((last, v)) if last == key => *v = value,
            _ => out.push((key.to_vec(), value)),
        }
    }
    out.retain(|(_, v)| !v.is_empty());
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

fn module_name(module: ModuleId) -> &'static str {
    match module {
        ModuleId::Main => "Main",
        ModuleId::Metadata => "Metadata",
        ModuleId::Royalty => "Royalty",
        ModuleId::RoleAssignment => "RoleAssignment",
    }
}

/// The entity's info at `at`; `None` when the index holds no `TypeInfo` for it then.
///
/// # Errors
/// [`DataError`].
pub fn entity_info(store: &Store, node: &NodeId, at: u64) -> Result<Option<ObjectInfo>, DataError> {
    Ok(substate_at(store, node, TYPE_INFO, &[0], at)?.and_then(|row| object_info(&row)))
}

/// The Gateway's `role_assignments`; `None` when the entity has no owner role then.
///
/// # Errors
/// [`DataError`].
pub fn role_assignments(
    store: &Store,
    enc: &AddressBech32Encoder,
    node: &NodeId,
    info: &ObjectInfo,
    at: u64,
) -> Result<Option<Value>, DataError> {
    let Some(owner) = substate_at(store, node, OWNER_ROLE, &[0], at)? else {
        return Ok(None);
    };
    let owner: OwnerRoleEntry = field(&owner).ok_or(DataError::Malformed)?;
    let updater = format!("{:?}", owner.updater);
    let owner = json!({
        "rule": access_rule_json(enc, &owner.rule).ok_or(DataError::Malformed)?,
        "updater": updater,
    });
    let mut explicit: HashMap<(String, &'static str), AccessRule> = HashMap::new();
    for (key, value) in map_at(store, node, ROLE_RULES, at)? {
        let key: ModuleRoleKey = scrypto_decode(&key).map_err(|_| DataError::Malformed)?;
        if let Some(rule) = entry::<AccessRule>(&value) {
            explicit.insert((key.key.key, module_name(key.module)), rule);
        }
    }
    let blueprint = &info.blueprint_info;
    let template_key = scrypto_encode(&BlueprintVersionKey {
        blueprint: blueprint.blueprint_id.blueprint_name.clone(),
        version: blueprint.blueprint_version,
    })
    .map_err(|_| DataError::Malformed)?;
    let package = blueprint.blueprint_id.package_address.into_node_id();
    let mut entries = Vec::new();
    if let Some(template) = substate_at(store, &package, AUTH_TEMPLATES, &template_key, at)? {
        let config: AuthConfig = entry(&template).ok_or(DataError::Malformed)?;
        if let MethodAuthTemplate::StaticRoleDefinition(definition) = config.method_auth
            && let RoleSpecification::Normal(roles) = definition.roles
        {
            // The Gateway keeps the template in a Postgres `jsonb`, which orders an object's
            // keys by length, then bytewise: the roles come back in that order.
            let mut roles: Vec<_> = roles.into_iter().collect();
            roles.sort_by(|(a, _), (b, _)| {
                (a.key.len(), a.key.as_bytes()).cmp(&(b.key.len(), b.key.as_bytes()))
            });
            for (role, updaters) in roles {
                entries.push(json!({
                    "role_key": role_key_json(&role.key, "Main"),
                    "updater_roles": updaters
                        .list
                        .iter()
                        .map(|u| role_key_json(&u.key, "Main"))
                        .collect::<Vec<_>>(),
                }));
            }
        }
    }
    if let ObjectType::Global { modules } = &info.object_type {
        if modules.contains_key(&AttachedModuleId::Metadata) {
            entries.extend(metadata_module_owner_entries());
        }
        if modules.contains_key(&AttachedModuleId::Royalty) {
            entries.extend(royalty_module_owner_entries());
        }
    }
    for entry in &mut entries {
        let name = entry["role_key"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let module = match entry["role_key"]["module"].as_str() {
            Some("Metadata") => "Metadata",
            Some("Royalty") => "Royalty",
            _ => "Main",
        };
        entry["assignment"] = match explicit.get(&(name, module)) {
            Some(rule) => json!({
                "resolution": "Explicit",
                "explicit_rule": access_rule_json(enc, rule).ok_or(DataError::Malformed)?,
            }),
            None => json!({"resolution": "Owner"}),
        };
    }
    Ok(Some(json!({"owner": owner, "entries": entries})))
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
    if let Some(row) = substate_at(store, node, MAIN_FIELDS, &[1], at)? {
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
        // The Gateway lists them as the node's receipt wrote them first (by the hash of each
        // key, which leads its sort key), latest first: by that hash, descending.
        let mut config = map_at(store, node, ROYALTY_CONFIG, at)?;
        config.sort_by_cached_key(|(key, _)| std::cmp::Reverse(hash(key).0));
        for (key, value) in config {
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

/// `royalty_vault_balance`, when the entity has a royalty vault whose amount the index knows.
fn royalty_balance(
    store: &Store,
    node: &NodeId,
    at: u64,
    details: &mut Value,
) -> Result<(), DataError> {
    if let Some(vault) = royalty_vault(store, node, at)?
        && let Some(amount) = vault_amount_at(store, &vault, at)?
    {
        details["royalty_vault_balance"] = json!(amount.to_string());
    }
    Ok(())
}

/// The vault an entity's royalties are paid into: a package's (its main field 0) or a
/// component's royalty module's (field 0); `None` when it has none.
///
/// # Errors
/// [`DataError`].
pub fn royalty_vault(store: &Store, node: &NodeId, at: u64) -> Result<Option<NodeId>, DataError> {
    let partition = if node.entity_type() == Some(EntityType::GlobalPackage) {
        MAIN_FIELDS
    } else {
        ROYALTY_FIELDS
    };
    let Some(row) = substate_at(store, node, partition, &[0], at)? else {
        return Ok(None);
    };
    let Some(ScryptoValue::Tuple { fields }) = field_payload(&row).and_then(unversion) else {
        return Err(DataError::Malformed);
    };
    fields
        .first()
        .and_then(node_of)
        .map(Some)
        .ok_or(DataError::Malformed)
}

/// A vault's amount at `at`: from its balance history, or its current balance when that was
/// written at or before `at`; `None` when the index cannot tell.
fn vault_amount_at(store: &Store, vault: &NodeId, at: u64) -> Result<Option<Decimal>, DataError> {
    let probe = vault_history_key(vault.as_bytes(), at);
    if let Some((_, balance)) = store
        .last_at_or_before(Table::VaultHistory, &probe)?
        .filter(|(k, _)| k.starts_with(vault.as_bytes()))
    {
        let attos: [u8; 24] = balance
            .as_slice()
            .try_into()
            .map_err(|_| DataError::Malformed)?;
        return Ok(Some(Decimal::from_attos(I192::from_le_bytes(&attos))));
    }
    let Some(row) = store.lookup(Table::VaultBalance, vault.as_bytes())? else {
        return Ok(None);
    };
    let (attos, written) = decode_vault_balance(&row).ok_or(DataError::Malformed)?;
    Ok((written <= at).then(|| Decimal::from_attos(I192::from_le_bytes(&attos))))
}

/// The Core API's `EntityReference` of an internal vault.
fn vault_reference(enc: &AddressBech32Encoder, vault: &NodeId) -> Result<Value, DataError> {
    let kind = match vault.entity_type() {
        Some(EntityType::InternalFungibleVault) => "InternalFungibleVault",
        Some(EntityType::InternalNonFungibleVault) => "InternalNonFungibleVault",
        _ => return Err(DataError::Malformed),
    };
    Ok(json!({
        "is_global": false,
        "entity_type": kind,
        "entity_address": encode(enc, vault)?,
    }))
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

fn validator_json(enc: &AddressBech32Encoder, v: &ValidatorState) -> Result<Value, DataError> {
    let sorted_key = v.sorted_key.as_ref().map(|(prefix, key)| {
        let db = [&prefix[..], &hash(key).0[..20], key].concat();
        json!({
            "key_type": "Sorted",
            "db_sort_key_hex": hex::encode(db),
            "sort_prefix_hex": hex::encode(prefix),
            "key_hex": hex::encode(key),
        })
    });
    Ok(json!({
        "sorted_key": sorted_key,
        "public_key": {"key_type": "EcdsaSecp256k1", "key_hex": hex::encode(v.key.0)},
        "is_registered": v.is_registered,
        "accepts_delegated_stake": v.accepts_delegated_stake,
        "validator_fee_factor": v.validator_fee_factor.to_string(),
        "validator_fee_change_request": v.validator_fee_change_request.as_ref().map(|c| json!({
            "epoch_effective": c.epoch_effective.number(),
            "new_fee_factor": c.new_fee_factor.to_string(),
        })),
        "stake_unit_resource_address": encode(enc, v.stake_unit_resource.as_node_id())?,
        "stake_xrd_vault": vault_reference(enc, v.stake_xrd_vault_id.as_node_id())?,
        "claim_token_resource_address": encode(enc, v.claim_nft.as_node_id())?,
        "pending_xrd_withdraw_vault":
            vault_reference(enc, v.pending_xrd_withdraw_vault_id.as_node_id())?,
        "locked_owner_stake_unit_vault":
            vault_reference(enc, v.locked_owner_stake_unit_vault_id.as_node_id())?,
        "pending_owner_stake_unit_unlock_vault":
            vault_reference(enc, v.pending_owner_stake_unit_unlock_vault_id.as_node_id())?,
        "pending_owner_stake_unit_withdrawals": v
            .pending_owner_stake_unit_withdrawals
            .iter()
            .map(|(epoch, amount)| json!({
                "epoch_unlocked": epoch.number(),
                "stake_unit_amount": amount.to_string(),
            }))
            .collect::<Vec<_>>(),
        "already_unlocked_owner_stake_unit_amount":
            v.already_unlocked_owner_stake_unit_amount.to_string(),
    }))
}

/// `Reference` or `Own`, or a newtype around one → its node.
fn node_of(value: &ScryptoValue) -> Option<NodeId> {
    match value {
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Reference(r),
        } => Some(r.0),
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Own(o),
        } => Some(o.0),
        // A newtype around one (`Vault`, `ResourceManager`).
        ScryptoValue::Tuple { fields } if fields.len() == 1 => node_of(&fields[0]),
        _ => None,
    }
}

fn pool_vault(
    enc: &AddressBech32Encoder,
    resource: &ScryptoValue,
    vault: &ScryptoValue,
) -> Result<Value, DataError> {
    Ok(json!({
        "vault": vault_reference(enc, &node_of(vault).ok_or(DataError::Malformed)?)?,
        "resource_address": encode(enc, &node_of(resource).ok_or(DataError::Malformed)?)?,
    }))
}

/// A pool's state (`OneResourcePool`, `TwoResourcePool`, `MultiResourcePool`).
fn pool_json(
    enc: &AddressBech32Encoder,
    name: &str,
    state: ScryptoValue,
) -> Result<Value, DataError> {
    let ScryptoValue::Tuple { fields } = state else {
        return Err(DataError::Malformed);
    };
    let [vaults, unit] = <[ScryptoValue; 2]>::try_from(fields).map_err(|_| DataError::Malformed)?;
    let unit = encode(enc, &node_of(&unit).ok_or(DataError::Malformed)?)?;
    Ok(match (name, vaults) {
        ("OneResourcePool", vault) => json!({
            "vault": vault_reference(enc, &node_of(&vault).ok_or(DataError::Malformed)?)?,
            "pool_unit_resource_address": unit,
        }),
        ("TwoResourcePool", ScryptoValue::Array { elements, .. }) => {
            let mut list = Vec::new();
            for pair in elements {
                let ScryptoValue::Tuple { fields } = pair else {
                    return Err(DataError::Malformed);
                };
                let [resource, vault] =
                    <[ScryptoValue; 2]>::try_from(fields).map_err(|_| DataError::Malformed)?;
                list.push(pool_vault(enc, &resource, &vault)?);
            }
            json!({"vaults": list, "pool_unit_resource_address": unit})
        }
        ("MultiResourcePool", ScryptoValue::Map { entries, .. }) => {
            let list = entries
                .iter()
                .map(|(resource, vault)| pool_vault(enc, resource, vault))
                .collect::<Result<Vec<_>, _>>()?;
            json!({"vaults": list, "pool_unit_resource_address": unit})
        }
        _ => return Err(DataError::Malformed),
    })
}

/// A native component's state in the Core API's JSON, as the Gateway keeps it; `None` for a
/// blueprint whose state the Gateway does not keep.
fn native_state(
    enc: &AddressBech32Encoder,
    package: radix_common::types::PackageAddress,
    name: &str,
    row: &[u8],
) -> Result<Option<Value>, DataError> {
    let value = || {
        field_payload(row)
            .and_then(unversion)
            .ok_or(DataError::Malformed)
    };
    Ok(match (package, name) {
        (ACCOUNT_PACKAGE, "Account") => {
            let ScryptoValue::Tuple { fields } = value()? else {
                return Err(DataError::Malformed);
            };
            let rule = match fields.first() {
                Some(ScryptoValue::Enum {
                    discriminator: 0, ..
                }) => "Accept",
                Some(ScryptoValue::Enum {
                    discriminator: 1, ..
                }) => "Reject",
                Some(ScryptoValue::Enum {
                    discriminator: 2, ..
                }) => "AllowExisting",
                _ => return Err(DataError::Malformed),
            };
            Some(json!({"default_deposit_rule": rule}))
        }
        (CONSENSUS_MANAGER_PACKAGE, "Validator") => {
            let state: ValidatorState = decode_value(&value()?).ok_or(DataError::Malformed)?;
            Some(validator_json(enc, &state)?)
        }
        (POOL_PACKAGE, "OneResourcePool" | "TwoResourcePool" | "MultiResourcePool") => {
            Some(pool_json(enc, name, value()?)?)
        }
        _ => None,
    })
}

/// A Scrypto component's state as programmatic JSON of its blueprint's state type; `None`
/// when the index lacks the blueprint's definition or schema.
fn scrypto_state(
    store: &Store,
    enc: &AddressBech32Encoder,
    node: &NodeId,
    info: &ObjectInfo,
    row: &[u8],
    at: u64,
) -> Result<Option<Value>, DataError> {
    let blueprint = &info.blueprint_info;
    let package = blueprint.blueprint_id.package_address.into_node_id();
    let key = scrypto_encode(&BlueprintVersionKey {
        blueprint: blueprint.blueprint_id.blueprint_name.clone(),
        version: blueprint.blueprint_version,
    })
    .map_err(|_| DataError::Malformed)?;
    let Some(definition) = substate_at(store, &package, BLUEPRINT_DEFINITIONS, &key, at)?
        .and_then(|row| blueprint_definition(&row))
    else {
        return Ok(None);
    };
    let Some(def) = definition
        .interface
        .state
        .fields
        .and_then(|(_, fields)| fields.into_iter().next())
        .map(|f| f.field)
    else {
        return Ok(None);
    };
    let (schema, type_id) = match def {
        BlueprintPayloadDef::Static(scoped) => substitution_schema(
            store,
            &package,
            &radix_common::prelude::GenericSubstitution::Local(scoped),
        )?,
        BlueprintPayloadDef::Generic(i) => {
            let substitution = blueprint
                .generic_substitutions
                .get(usize::from(i))
                .ok_or(DataError::Malformed)?;
            substitution_schema(store, node, substitution)?
        }
    };
    let payload = field_payload(row).ok_or(DataError::Malformed)?;
    let payload = scrypto_encode(&payload).map_err(|_| DataError::Malformed)?;
    Ok(programmatic_json_named(&payload, &schema, type_id, enc))
}

#[cfg(test)]
#[path = "details_state_tests.rs"]
mod tests;
