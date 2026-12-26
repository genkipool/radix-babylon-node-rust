//! What a resource is to the network itself (`native_resource_details`), as the Gateway's
//! `NativeResourceDetailsResolver` tells it: XRD, a system badge, a validator's stake units or
//! claims, a pool's units, an access controller's recovery badge.
//!
//! The Gateway links a unit to its issuer as it indexes the issuer. Here the resource's metadata
//! leads to the issuer (the engine writes `pool`, `validator` or `access_controller` in it), and
//! the issuer's state confirms it: anyone may write that metadata in a resource of their own.

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::{
    ACCOUNT_OWNER_BADGE, ED25519_SIGNATURE_RESOURCE, GLOBAL_CALLER_RESOURCE, IDENTITY_OWNER_BADGE,
    PACKAGE_OF_DIRECT_CALLER_RESOURCE, PACKAGE_OWNER_BADGE, SECP256K1_SIGNATURE_RESOURCE,
    SYSTEM_EXECUTION_RESOURCE, VALIDATOR_OWNER_BADGE, XRD,
};
use radix_common::data::scrypto::ScryptoValue;
use radix_common::math::{CheckedDiv, CheckedMul, Decimal, U256};
use radix_common::prelude::{NodeId, ResourceAddress};
use radix_common::types::EntityType;
use radixd_index_store::{Rows, Table, View};
use radixd_ingest::{token_string, unversion};
use serde_json::{Value, json};

use super::named::NamedValues;
use super::state_json::{node_of, pool_parts};
use super::validator::ValidatorState;
use super::vaults::vault_amount_at;
use super::{MAIN_FIELDS, encode};
use crate::nf_data::DataError;
use crate::substates::{field, field_payload, substate_at};

const WELL_KNOWN: [(ResourceAddress, &str); 10] = [
    (XRD, "Xrd"),
    (PACKAGE_OWNER_BADGE, "PackageOwnerBadge"),
    (ACCOUNT_OWNER_BADGE, "AccountOwnerBadge"),
    (IDENTITY_OWNER_BADGE, "IdentityOwnerBadge"),
    (VALIDATOR_OWNER_BADGE, "ValidatorOwnerBadge"),
    (SECP256K1_SIGNATURE_RESOURCE, "Secp256k1SignatureResource"),
    (ED25519_SIGNATURE_RESOURCE, "Ed25519SignatureResource"),
    (GLOBAL_CALLER_RESOURCE, "GlobalCallerResource"),
    (
        PACKAGE_OF_DIRECT_CALLER_RESOURCE,
        "PackageOfDirectCallerResource",
    ),
    (SYSTEM_EXECUTION_RESOURCE, "SystemExecutionResource"),
];

/// What `resource` is to the network at `at`; `None` for any other resource.
///
/// # Errors
/// The store's; a malformed row or substate; or [`DataError::Malformed`] when the index lacks
/// the balance or resource of a vault that backs its units.
pub(super) fn native_resource_details(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    resource: &NodeId,
    at: u64,
) -> Result<Option<Value>, DataError> {
    if let Some((_, kind)) = WELL_KNOWN.iter().find(|(a, _)| a.as_node_id() == resource) {
        return Ok(Some(json!({"kind": kind})));
    }
    let mut metadata = NamedValues::new(store, at);
    for key in ["pool", "validator", "access_controller"] {
        let Some(issuer) = metadata.address(resource, key)? else {
            continue;
        };
        if let Some(details) = issued_by(store, enc, &issuer, resource, at)? {
            return Ok(Some(details));
        }
    }
    Ok(None)
}

/// What `resource` is to `issuer`, when its state names it.
fn issued_by(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    issuer: &NodeId,
    resource: &NodeId,
    at: u64,
) -> Result<Option<Value>, DataError> {
    let (blueprint, kind) = match issuer.entity_type() {
        Some(EntityType::GlobalValidator) => ("Validator", "ValidatorLiquidStakeUnit"),
        Some(EntityType::GlobalOneResourcePool) => ("OneResourcePool", "OneResourcePoolUnit"),
        Some(EntityType::GlobalTwoResourcePool) => ("TwoResourcePool", "TwoResourcePoolUnit"),
        Some(EntityType::GlobalMultiResourcePool) => ("MultiResourcePool", "MultiResourcePoolUnit"),
        Some(EntityType::GlobalAccessController) => {
            ("AccessController", "AccessControllerRecoveryBadge")
        }
        _ => return Ok(None),
    };
    let Some(row) = substate_at(store, issuer, MAIN_FIELDS, &[0], at)? else {
        return Ok(None);
    };
    let address = encode(enc, issuer)?;
    let (vaults, issuer_field) = match blueprint {
        "AccessController" => {
            let badge = recovery_badge(&row).ok_or(DataError::Malformed)?;
            let told = json!({"kind": kind, "access_controller_address": address});
            return Ok((badge == *resource).then_some(told));
        }
        "Validator" => {
            let state: ValidatorState = field(&row).ok_or(DataError::Malformed)?;
            if state.claim_nft.as_node_id() == resource {
                return Ok(Some(
                    json!({"kind": "ValidatorClaimNft", "validator_address": address}),
                ));
            }
            if state.stake_unit_resource.as_node_id() != resource {
                return Ok(None);
            }
            (vec![state.stake_xrd_vault_id.0], "validator_address")
        }
        pool => {
            let state = field_payload(&row)
                .and_then(unversion)
                .ok_or(DataError::Malformed)?;
            let (vaults, unit) = pool_parts(pool, state)?;
            if unit != *resource {
                return Ok(None);
            }
            let vaults = vaults.into_iter().map(|(_, vault)| vault).collect();
            (vaults, "pool_address")
        }
    };
    let values = redemption_values(store, enc, resource, &vaults, at)?;
    let mut told = json!({
        "kind": kind,
        "redemption_resource_count": values.len(),
        "unit_redemption_value": values,
    });
    told[issuer_field] = json!(address);
    Ok(Some(told))
}

/// What one unit is worth of each vault behind it; without an amount when there are no units.
fn redemption_values(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    unit: &NodeId,
    vaults: &[NodeId],
    at: u64,
) -> Result<Vec<Value>, DataError> {
    // The engine tracks the supply of the units of pools and validators.
    let supply = substate_at(store, unit, MAIN_FIELDS, &[1], at)?.ok_or(DataError::Malformed)?;
    let supply: Decimal = field(&supply).ok_or(DataError::Malformed)?;
    vaults
        .iter()
        .map(|vault| {
            let held = store
                .lookup(Table::VaultResource, vault.as_bytes())?
                .and_then(|row| row.try_into().ok())
                .map(NodeId)
                .ok_or(DataError::Malformed)?;
            let mut item = json!({"resource_address": encode(enc, &held)?});
            if supply.is_positive() {
                let balance = vault_amount_at(store, vault, at)?.ok_or(DataError::Malformed)?;
                let amount = per_unit(balance, supply).ok_or(DataError::Malformed)?;
                item["amount"] = json!(amount);
            }
            Ok(item)
        })
        .collect()
}

/// `balance / supply`, cut to 18 decimals; `None` when either is negative or `supply` is zero.
/// The result may not fit a [`Decimal`] (a full vault over one atto of units), but always fits
/// here: an amount has at most 191 bits and 10^18 has 60.
fn per_unit(balance: Decimal, supply: Decimal) -> Option<String> {
    let attos = |amount: Decimal| U256::try_from(amount.attos()).ok();
    let one = attos(Decimal::ONE)?;
    let worth = attos(balance)?
        .checked_mul(one)?
        .checked_div(attos(supply)?)?;
    Some(token_string(worth))
}

/// The recovery badge in an access controller's state, of either version: the last field but
/// one of both (the second added a vault for fees before it).
fn recovery_badge(row: &[u8]) -> Option<NodeId> {
    let ScryptoValue::Enum {
        discriminator: 0 | 1,
        fields,
    } = field_payload(row)?
    else {
        return None;
    };
    let [ScryptoValue::Tuple { fields }] = fields.as_slice() else {
        return None;
    };
    let badge = fields.len().checked_sub(2)?;
    node_of(fields.get(badge)?)
}

#[cfg(test)]
#[path = "native_resources_tests.rs"]
mod tests;
