//! The `state` of native components (validators, pools) and of Scrypto components.

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::{ACCOUNT_PACKAGE, CONSENSUS_MANAGER_PACKAGE, POOL_PACKAGE};
use radix_common::data::scrypto::{ScryptoCustomValue, ScryptoValue, scrypto_encode};
use radix_common::prelude::NodeId;
use radix_engine_interface::blueprints::package::{BlueprintPayloadDef, BlueprintVersionKey};
use radix_engine_interface::types::ObjectInfo;
use radixd_index_store::View;
use radixd_ingest::{blueprint_definition, unversion};
use serde_json::{Value, json};

use super::validator::{ValidatorState, validator_json};
use super::vaults::vault_reference;
use super::{BLUEPRINT_DEFINITIONS, encode};
use crate::nf_data::{DataError, substitution_schema};
use crate::sbor_json::programmatic_json_named;
use crate::substates::{decode_value, field_payload, substate_at};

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
pub(super) fn native_state(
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
