//! The `state` of native components (validators, pools, access controllers) and of Scrypto components.

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::{
    ACCESS_CONTROLLER_PACKAGE, ACCOUNT_PACKAGE, CONSENSUS_MANAGER_PACKAGE, POOL_PACKAGE,
};
use radix_common::data::scrypto::{ScryptoCustomValue, ScryptoValue, scrypto_encode};
use radix_common::prelude::NodeId;
use radix_engine_interface::blueprints::package::{BlueprintPayloadDef, BlueprintVersionKey};
use radix_engine_interface::types::ObjectInfo;
use radixd_index_store::View;
use radixd_ingest::{blueprint_definition, unversion};
use serde_json::{Value, json};

use super::access_controller::{access_controller_json, access_controller_state};
use super::validator::{ValidatorState, validator_json};
use super::vaults::vault_reference;
use crate::account_rules::{default_rule, default_rule_name};
use crate::address::encode;
use crate::nf_data::{DataError, substitution_schema};
use crate::sbor_json::programmatic_json_named;
use crate::substates::{decode_value, substate_at};
use radixd_ingest::BLUEPRINT_DEFINITIONS_PARTITION;
use radixd_ingest::field_payload;

/// `Reference` or `Own`, or a newtype around one → its node.
pub(super) fn node_of(value: &ScryptoValue) -> Option<NodeId> {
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

/// A pool's vaults, each with its resource, and its units' resource.
pub(super) type PoolParts = (Vec<(Option<NodeId>, NodeId)>, NodeId);

/// A pool's vaults, each with its resource when the state says it (that of a `OneResourcePool`
/// does not), and its units' resource.
///
/// # Errors
/// [`DataError::Malformed`] for a state of another shape.
pub(super) fn pool_parts(name: &str, state: ScryptoValue) -> Result<PoolParts, DataError> {
    let node = |value: &ScryptoValue| node_of(value).ok_or(DataError::Malformed);
    let ScryptoValue::Tuple { fields } = state else {
        return Err(DataError::Malformed);
    };
    let [vaults, unit] = <[ScryptoValue; 2]>::try_from(fields).map_err(|_| DataError::Malformed)?;
    let vaults = match (name, vaults) {
        ("OneResourcePool", vault) => vec![(None, node(&vault)?)],
        ("TwoResourcePool", ScryptoValue::Array { elements, .. }) => elements
            .into_iter()
            .map(|pair| {
                let ScryptoValue::Tuple { fields } = pair else {
                    return Err(DataError::Malformed);
                };
                let [resource, vault] =
                    <[ScryptoValue; 2]>::try_from(fields).map_err(|_| DataError::Malformed)?;
                Ok((Some(node(&resource)?), node(&vault)?))
            })
            .collect::<Result<_, _>>()?,
        ("MultiResourcePool", ScryptoValue::Map { entries, .. }) => entries
            .iter()
            .map(|(resource, vault)| Ok((Some(node(resource)?), node(vault)?)))
            .collect::<Result<_, DataError>>()?,
        _ => return Err(DataError::Malformed),
    };
    Ok((vaults, node(&unit)?))
}

/// A pool's state (`OneResourcePool`, `TwoResourcePool`, `MultiResourcePool`).
fn pool_json(
    enc: &AddressBech32Encoder,
    name: &str,
    state: ScryptoValue,
) -> Result<Value, DataError> {
    let (vaults, unit) = pool_parts(name, state)?;
    let unit = encode(enc, &unit)?;
    if let [(None, vault)] = vaults.as_slice() {
        return Ok(json!({
            "vault": vault_reference(enc, vault)?,
            "pool_unit_resource_address": unit,
        }));
    }
    let vaults = vaults
        .iter()
        .map(|(resource, vault)| {
            let resource = resource.as_ref().ok_or(DataError::Malformed)?;
            Ok(json!({
                "vault": vault_reference(enc, vault)?,
                "resource_address": encode(enc, resource)?,
            }))
        })
        .collect::<Result<Vec<_>, DataError>>()?;
    Ok(json!({"vaults": vaults, "pool_unit_resource_address": unit}))
}

/// A native component's state in the Core API's JSON, as the Gateway keeps it; `None` for a
/// blueprint whose state the Gateway does not keep.
pub(super) fn native_state(
    enc: &AddressBech32Encoder,
    package: radix_common::types::PackageAddress,
    name: &str,
    row: &[u8],
) -> Result<Option<Value>, DataError> {
    let value = || {
        field_payload(row)
            .ok()
            .and_then(unversion)
            .ok_or(DataError::Malformed)
    };
    Ok(match (package, name) {
        (ACCOUNT_PACKAGE, "Account") => {
            let rule = default_rule(row)?;
            Some(json!({"default_deposit_rule": default_rule_name(rule)}))
        }
        (CONSENSUS_MANAGER_PACKAGE, "Validator") => {
            let state: ValidatorState = decode_value(&value()?).ok_or(DataError::Malformed)?;
            Some(validator_json(enc, &state)?)
        }
        (POOL_PACKAGE, "OneResourcePool" | "TwoResourcePool" | "MultiResourcePool") => {
            Some(pool_json(enc, name, value()?)?)
        }
        (ACCESS_CONTROLLER_PACKAGE, "AccessController") => {
            let state = access_controller_state(row).ok_or(DataError::Malformed)?;
            Some(access_controller_json(enc, &state)?)
        }
        _ => None,
    })
}

/// A Scrypto component's state as programmatic JSON of its blueprint's state type; `None`
/// when the index lacks the blueprint's definition or schema.
pub(super) fn scrypto_state(
    store: &View<'_>,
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
    let Some(definition) = substate_at(store, &package, BLUEPRINT_DEFINITIONS_PARTITION, &key, at)?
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
    let payload = field_payload(row).map_err(|_| DataError::Malformed)?;
    let payload = scrypto_encode(&payload).map_err(|_| DataError::Malformed)?;
    Ok(programmatic_json_named(&payload, &schema, type_id, enc))
}

#[cfg(test)]
#[path = "state_json_tests.rs"]
mod tests;
