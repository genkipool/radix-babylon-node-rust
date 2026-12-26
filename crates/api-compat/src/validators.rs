//! `/state/validators/list`: every validator there was at a version, as the Gateway's
//! `ValidatorQuerier.StateValidatorsList` writes them: its four vaults, its state, its part in
//! the epoch's active set, its first page of metadata and the fee factor in force.
//!
//! The Gateway lists them in the order it first saw them: by the transaction that created each,
//! then as that transaction's receipt lists its new entities. A validator's vaults are created
//! with it, and receipts list them in the same order, so its stake vault's creation gives it.
//! The active set is the one the consensus manager holds then, written at each epoch change.
//!
//! Known difference: the cursor is this index's own (a Gateway's reads as the first page).

use std::collections::BTreeMap;

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::{CONSENSUS_MANAGER, XRD};
use radix_common::math::{CheckedAdd, CheckedDiv, CheckedMul, Decimal, I192};
use radix_common::prelude::{ComponentAddress, IndexMap, NodeId, ScryptoSbor, Secp256k1PublicKey};
use radix_common::types::EntityType;
use radixd_index_store::{
    Rows, Table, View, decode_entity_vault, decode_u64_value, entity_vault_key, first_seen_value,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::details_state::encode;
use crate::details_state::validator::{ValidatorState, validator_json};
use crate::kv::DEFINITIONS_READ_LIMIT;
use crate::lockers::balance_at;
use crate::metadata::metadata_page;
use crate::model::EntityMetadataItem;
use crate::nf_data::DataError;
use crate::paging::{cursor_bytes, cursor_text};
use crate::substates::{field, substate_at};
use radixd_ingest::{MAIN_FIELDS_PARTITION, VALIDATOR_SET_FIELD};

/// The Gateway's `ValidatorsPageSize`.
pub(crate) const PAGE_SIZE: usize = 1000;

/// How many metadata items each validator comes with: the Gateway's `DefaultPageSize`.
const METADATA_ITEMS: usize = crate::fungibles::PAGE_SIZE;

/// The active validators, the most staked first.
type Stakes = IndexMap<ComponentAddress, ActiveValidator>;

/// radix-engine's `CurrentValidatorSetSubstate`, mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub(crate) struct ActiveSet {
    pub(crate) validators_by_stake_desc: Stakes,
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub(crate) struct ActiveValidator {
    pub(crate) key: Secp256k1PublicKey,
    pub(crate) stake: Decimal,
}

/// Why the validators cannot be listed.
#[derive(Debug)]
pub(crate) enum ListError {
    Unread(DataError),
    /// The index holds no active set: an earlier radixd, which did not keep it, made it.
    NoActiveSet,
    /// The index does not go back to a vault's balance then.
    NoHistory,
}

impl<E: Into<DataError>> From<E> for ListError {
    fn from(e: E) -> Self {
        Self::Unread(e.into())
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ValidatorsPage {
    /// How many there are from this page on.
    total_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
    items: Vec<ValidatorItem>,
}

#[derive(Debug, Serialize)]
struct ValidatorItem {
    address: String,
    stake_vault: VaultItem,
    pending_xrd_withdraw_vault: VaultItem,
    locked_owner_stake_unit_vault: VaultItem,
    pending_owner_stake_unit_unlock_vault: VaultItem,
    state: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    active_in_epoch: Option<Value>,
    metadata: MetadataItems,
    effective_fee_factor: Value,
}

#[derive(Debug, Serialize)]
struct VaultItem {
    balance: String,
    last_changed_at_state_version: u64,
    address: String,
}

#[derive(Debug, Serialize)]
struct MetadataItems {
    total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
    items: Vec<EntityMetadataItem>,
}

/// A validator's place in the list: the version that created it, its stake vault's place among
/// that transaction's, and itself.
type Place = (u64, u32, [u8; NodeId::LENGTH]);

fn place_bytes((created, place, node): &Place) -> Vec<u8> {
    [&first_seen_value(*created, *place)[..], node].concat()
}

/// The validators there were at `at`, by place, with the state each had then.
fn validators_at(store: &View<'_>, at: u64) -> Result<BTreeMap<Place, ValidatorState>, DataError> {
    let mut out = BTreeMap::new();
    let kind = [EntityType::GlobalValidator as u8];
    for (key, value) in store.scan_prefix(Table::GlobalEntity, &kind)? {
        let node: [u8; NodeId::LENGTH] = key
            .as_slice()
            .try_into()
            .map_err(|_| DataError::Malformed)?;
        let created = decode_u64_value(&value).ok_or(DataError::Malformed)?;
        if created > at {
            continue;
        }
        let state: ValidatorState =
            substate_at(store, &NodeId(node), MAIN_FIELDS_PARTITION, &[0], at)?
                .and_then(|row| field(&row))
                .ok_or(DataError::Malformed)?;
        let vault = state.stake_xrd_vault_id.as_node_id();
        let vault = entity_vault_key(&node, XRD.as_node_id().as_bytes(), vault.as_bytes());
        let (_, place) = store
            .lookup(Table::EntityVault, &vault)?
            .and_then(|row| decode_entity_vault(&row))
            .ok_or(DataError::Malformed)?;
        out.insert((created, place, node), state);
    }
    Ok(out)
}

/// `stake` of `total` in percent, cut to 18 decimals as the Gateway's `TokenAmount` cuts it.
fn percentage(stake: Decimal, total: Decimal) -> Option<f64> {
    let hundred = I192::from(100u32).checked_mul(Decimal::ONE.attos())?;
    let share = stake
        .attos()
        .checked_mul(hundred)?
        .checked_div(total.attos())?;
    Decimal::from_attos(share).to_string().parse().ok()
}

/// `effective_fee_factor` in `epoch` (`ValidatorEffectiveFeeFactorProvider`).
fn fee_factor(state: &ValidatorState, epoch: u64) -> Value {
    let now = state.validator_fee_factor.to_string();
    let Some(change) = &state.validator_fee_change_request else {
        return json!({"current": {"fee_factor": now}});
    };
    let new = change.new_fee_factor.to_string();
    let effective = change.epoch_effective.number();
    if epoch >= effective {
        return json!({"current": {"fee_factor": new}});
    }
    json!({
        "current": {"fee_factor": now},
        "pending": {"fee_factor": new, "epoch_effective": effective},
    })
}

/// The epoch's active set at `at`, and its whole stake; `None` before the first epoch change.
fn active_set(store: &View<'_>, at: u64) -> Result<Option<(Stakes, Decimal)>, ListError> {
    let manager = CONSENSUS_MANAGER.as_node_id();
    let set = substate_at(
        store,
        manager,
        MAIN_FIELDS_PARTITION,
        &[VALIDATOR_SET_FIELD],
        at,
    )?
    .ok_or(ListError::NoActiveSet)?;
    let set: ActiveSet = field(&set).ok_or(DataError::Malformed)?;
    let active = set.validators_by_stake_desc;
    let total_stake = active
        .values()
        .try_fold(I192::ZERO, |sum, v| sum.checked_add(v.stake.attos()))
        .map(Decimal::from_attos)
        .ok_or(DataError::Malformed)?;
    Ok((!active.is_empty()).then_some((active, total_stake)))
}

/// `active_in_epoch` of a validator of an active set whose whole stake is `total`.
fn active_json(validator: &ActiveValidator, total: Decimal) -> Result<Value, DataError> {
    Ok(json!({
        "stake": validator.stake.to_string(),
        "stake_percentage": percentage(validator.stake, total).ok_or(DataError::Malformed)?,
        "key": {"key_type": "EcdsaSecp256k1", "key_hex": hex::encode(validator.key.0)},
    }))
}

/// The list's item of the validator `node`, whose state at version `at`, in `epoch`, is `state`.
fn validator_item(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    (at, epoch): (u64, u64),
    (node, state): (&NodeId, &ValidatorState),
    active_in_epoch: Option<Value>,
) -> Result<ValidatorItem, ListError> {
    let vault = |node: &NodeId| -> Result<VaultItem, ListError> {
        let (balance, written) = balance_at(store, node, at)?.ok_or(ListError::NoHistory)?;
        Ok(VaultItem {
            balance: balance.to_string(),
            last_changed_at_state_version: written,
            address: encode(enc, node)?,
        })
    };
    let paging = (None, METADATA_ITEMS);
    let (total_count, metadata, next_cursor) =
        metadata_page(store, enc, node, at, paging, DEFINITIONS_READ_LIMIT)?;
    Ok(ValidatorItem {
        address: encode(enc, node)?,
        stake_vault: vault(state.stake_xrd_vault_id.as_node_id())?,
        pending_xrd_withdraw_vault: vault(state.pending_xrd_withdraw_vault_id.as_node_id())?,
        locked_owner_stake_unit_vault: vault(state.locked_owner_stake_unit_vault_id.as_node_id())?,
        pending_owner_stake_unit_unlock_vault: vault(
            state.pending_owner_stake_unit_unlock_vault_id.as_node_id(),
        )?,
        state: validator_json(enc, state)?,
        active_in_epoch,
        metadata: MetadataItems {
            total_count,
            next_cursor,
            items: metadata,
        },
        effective_fee_factor: fee_factor(state, epoch),
    })
}

/// The page from `cursor` of the validators at version `at`, which stands in `epoch`.
///
/// # Errors
/// [`ListError`].
pub(crate) fn validators_page(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    (at, epoch): (u64, u64),
    (cursor, limit): (Option<&str>, usize),
) -> Result<ValidatorsPage, ListError> {
    let Some((active, total_stake)) = active_set(store, at)? else {
        // Before the first epoch change the Gateway lists none.
        return Ok(ValidatorsPage {
            total_count: 0,
            next_cursor: None,
            items: Vec::new(),
        });
    };
    let from = cursor.and_then(cursor_bytes).unwrap_or_default();
    let mut left = validators_at(store, at)?;
    left.retain(|place, _| place_bytes(place) >= from);
    let next_cursor = left
        .keys()
        .nth(limit)
        .map(|place| cursor_text(&place_bytes(place)));

    let mut items = Vec::new();
    for ((_, _, node), state) in left.iter().take(limit) {
        let node = NodeId(*node);
        let active_in_epoch = ComponentAddress::try_from(node)
            .ok()
            .and_then(|address| active.get(&address))
            .map(|validator| active_json(validator, total_stake))
            .transpose()?;
        let of = (&node, state);
        items.push(validator_item(
            store,
            enc,
            (at, epoch),
            of,
            active_in_epoch,
        )?);
    }
    Ok(ValidatorsPage {
        total_count: left.len(),
        next_cursor,
        items,
    })
}

#[cfg(test)]
#[path = "validators_tests.rs"]
pub(crate) mod tests;
