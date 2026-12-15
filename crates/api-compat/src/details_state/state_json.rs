//! The `state` of native components (validators, pools) and of Scrypto components.

use super::*;

pub(super) fn validator_json(
    enc: &AddressBech32Encoder,
    v: &ValidatorState,
) -> Result<Value, DataError> {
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
