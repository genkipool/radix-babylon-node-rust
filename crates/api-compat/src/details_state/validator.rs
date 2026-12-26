//! A validator's `state`: radix-engine's `ValidatorSubstate`, mirrored, and its Core API JSON.

use std::collections::BTreeMap;

use radix_common::address::AddressBech32Encoder;
use radix_common::crypto::hash;
use radix_common::data::scrypto::model::Own;
use radix_common::math::Decimal;
use radix_common::prelude::{Epoch, ResourceAddress, ScryptoSbor, Secp256k1PublicKey};
use serde_json::{Value, json};

use super::vaults::vault_reference;
use crate::address::encode;
use crate::nf_data::DataError;

/// radix-engine's `ValidatorSubstate`, mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub(crate) struct ValidatorState {
    pub(crate) sorted_key: Option<([u8; 2], Vec<u8>)>,
    pub(crate) key: Secp256k1PublicKey,
    pub(crate) is_registered: bool,
    pub(crate) accepts_delegated_stake: bool,
    pub(crate) validator_fee_factor: Decimal,
    pub(crate) validator_fee_change_request: Option<FeeChange>,
    pub(crate) stake_unit_resource: ResourceAddress,
    pub(crate) stake_xrd_vault_id: Own,
    pub(crate) claim_nft: ResourceAddress,
    pub(crate) pending_xrd_withdraw_vault_id: Own,
    pub(crate) locked_owner_stake_unit_vault_id: Own,
    pub(crate) pending_owner_stake_unit_unlock_vault_id: Own,
    pub(crate) pending_owner_stake_unit_withdrawals: BTreeMap<Epoch, Decimal>,
    pub(crate) already_unlocked_owner_stake_unit_amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub(crate) struct FeeChange {
    pub(crate) epoch_effective: Epoch,
    pub(crate) new_fee_factor: Decimal,
}

pub(crate) fn validator_json(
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
