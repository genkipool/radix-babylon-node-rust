//! From a ledger receipt (as the chain holds it) to what the indexes need. Pure functions: the
//! caller brings receipts already verified against the signed roots.
// Its numbers come from outside: every sum says what it does when it does not fit.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![warn(missing_docs)]

use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;
use radixd_ledger_types::LedgerTransactionReceipt;

mod account_rules;
mod ancestry;
mod balances;
mod emissions;
mod entity_changes;
mod implicit;
mod lockers;
mod map_writes;
mod metadata;
mod nf_changes;
mod nf_schema;
mod package_code;
mod partition;
mod reached;
mod role_badges;
mod substates;
mod supply;
mod versioned;

pub use account_rules::{
    AUTHORIZED_DEPOSITORS_PARTITION, RESOURCE_PREFERENCES_PARTITION, account_rule_writes,
    is_account,
};
pub use ancestry::{
    Ancestry, AncestryError, AncestryLookup, Climb, Learned, Parent, climb, owner_above,
    vault_resource,
};
pub use balances::{
    BalanceError, VaultChange, fungible_vault_amount, fungible_vault_changes,
    fungible_vault_deltas, non_fungible_vault_changes, non_fungible_vaults_touched,
    vault_creation_order,
};
pub use emissions::{Emission, validator_emissions};
pub use entity_changes::{ChangeError, EntityChanges, FeeKind, entity_changes};
pub use implicit::{Implied, implied_blueprints, implied_by_user};
pub use lockers::{
    ACCOUNT_CLAIMS_PARTITION, LockerClaim, locker_claim, locker_claims, owned_node, referenced_node,
};
pub use map_writes::MapWrite;
pub use metadata::{
    METADATA_PARTITION, global_entities_created, metadata_entry, metadata_key_name, metadata_writes,
};
pub use nf_changes::{
    NonFungibleChange, VaultIdChange, burned_ids, is_burned_entry, minted_ids,
    non_fungible_changes, vault_id_changes,
};
pub use nf_schema::{
    BLUEPRINT_DEFINITIONS_PARTITION, DataWrite, KV_ENTRIES_PARTITION, NotAnEntry,
    SCHEMAS_PARTITION, blueprint_definition, blueprint_definition_key, blueprint_type,
    blueprint_type_writes, blueprint_types, data_type, entry_parts, entry_payload, entry_value,
    id_type, kv_type_writes, kv_types, kv_writes, nf_data_type_writes, nf_data_writes,
    nf_id_type_writes, object_info, schema_entry, schema_key, schema_writes, storage_order_place,
};
pub use package_code::{
    CodeTouch, OriginalCode, PACKAGE_ORIGINAL_CODE_PARTITION, code_hash_of_key, code_touches,
    original_code, original_codes, vm_type_name,
};
pub use partition::{vault_balance_writes, vault_balance_written};
pub use reached::{VaultMovement, affected_entities, event_emitters, vault_movements};
pub use role_badges::{RoleBadge, role_badges, rule_badges, substate_badges};
pub use substates::{
    MAIN_FIELDS_PARTITION, OWNER_ROLE_PARTITION, PACKAGE_AUTH_TEMPLATE_PARTITION,
    PACKAGE_VM_TYPE_PARTITION, ROLE_RULES_PARTITION, ROYALTY_CONFIG_PARTITION,
    ROYALTY_FIELDS_PARTITION, SubstateWrite, TYPE_INFO_PARTITION, VALIDATOR_SET_FIELD,
    blueprint_touches, kept, substate_key_bytes, substate_writes,
};
pub use supply::{ATTOS_PER_TOKEN, Supply, SupplyError, supply_changes, token_string};
pub use versioned::{decode_versioned, field_payload, field_value, unversion, unversioned};

/// The event a fungible vault emits when it pays a fee at finalization (radix-engine
/// `blueprints/resource/events/fungible_vault.rs`), mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct PayFeeEvent {
    amount: Decimal,
}

/// A fungible vault's deposit, and a fungible resource's burn: the same one-`Decimal` shape.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct AmountEvent {
    amount: Decimal,
}

const PAY_FEE_EVENT: &str = "PayFeeEvent";
const DEPOSIT_EVENT: &str = "DepositEvent";
const BURN_EVENT: &str = "BurnFungibleResourceEvent";

/// Why a fee cannot be derived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeeError {
    /// A fee event whose data does not decode.
    Undecodable,
    /// The sum does not fit a `Decimal`.
    Overflow,
    /// Fees were paid but the finalization's deposit to the consensus manager is not where the
    /// engine puts it (right after the last fee payment).
    NoFinalizationDeposit,
    /// A fee amount below zero, or a finalization deposit and burn that leave no tip of 0 or
    /// more: not what the engine pays, so never read as a negative fee or tip.
    Negative,
}

fn is_pay_fee(event: &radixd_ledger_types::ApplicationEvent) -> bool {
    paying_vault(event).is_some()
}

/// The fungible vault a fee payment event was emitted by (`None`: not a fee payment).
fn paying_vault(event: &radixd_ledger_types::ApplicationEvent) -> Option<NodeId> {
    match &event.type_id.0 {
        Emitter::Method(node, ModuleId::Main)
            if node.entity_type() == Some(EntityType::InternalFungibleVault)
                && event.type_id.1 == PAY_FEE_EVENT =>
        {
            Some(*node)
        }
        _ => None,
    }
}

fn amount_of(event: &radixd_ledger_types::ApplicationEvent) -> Result<Decimal, FeeError> {
    // A negative deposit or burn always leaves a negative share, refused below.
    scrypto_decode::<AmountEvent>(&event.data)
        .map(|e| e.amount)
        .map_err(|_| FeeError::Undecodable)
}

/// The vaults that paid the fee and how much each paid, in event order (a vault paying twice
/// is summed).
///
/// # Errors
/// A fee event that does not decode, or an overflowing sum.
pub fn paying_vaults(
    receipt: &LedgerTransactionReceipt,
) -> Result<IndexMap<NodeId, Decimal>, FeeError> {
    let mut paid: IndexMap<NodeId, Decimal> = index_map_new();
    for (event, vault) in receipt
        .application_events
        .iter()
        .filter_map(|e| Some((e, paying_vault(e)?)))
    {
        let amount = scrypto_decode::<PayFeeEvent>(&event.data)
            .map_err(|_| FeeError::Undecodable)?
            .amount;
        if amount.is_negative() {
            return Err(FeeError::Negative);
        }
        let entry = paid.entry(vault).or_insert(Decimal::ZERO);
        *entry = entry.checked_add(amount).ok_or(FeeError::Overflow)?;
    }
    Ok(paid)
}

/// Finalization's deposit to the consensus manager and the XRD it burned (zero when it burned
/// nothing); `None` when no fee was paid.
fn finalization(
    receipt: &LedgerTransactionReceipt,
) -> Result<Option<(Decimal, Decimal)>, FeeError> {
    let events = &receipt.application_events;
    let Some(last_payment) = events.iter().rposition(is_pay_fee) else {
        return Ok(None);
    };
    let mut after = events.iter().skip(last_payment.saturating_add(1));
    let deposit = match after.next() {
        Some(e)
            if e.type_id.1 == DEPOSIT_EVENT
                && matches!(&e.type_id.0, Emitter::Method(node, ModuleId::Main)
                    if node.entity_type() == Some(EntityType::InternalFungibleVault)) =>
        {
            amount_of(e)?
        }
        _ => return Err(FeeError::NoFinalizationDeposit),
    };
    let burn = match after.next() {
        Some(e)
            if e.type_id.1 == BURN_EVENT
                && e.type_id.0 == Emitter::Method(XRD.into_node_id(), ModuleId::Main) =>
        {
            amount_of(e)?
        }
        _ => Decimal::ZERO,
    };
    Ok(Some((deposit, burn)))
}

/// The consensus manager's two shares, as the node reports them: the network fee it keeps for
/// proposer and validators (`FeeDistributed`, `N - burn = 2q`) and the tip (`TipDistributed`).
/// Finalization (radix-engine `system_callback.rs`, `fee_summary.rs`) deposits `tip + 2q`
/// (`q = floor(N / 4)` in attos of the network fee `N`) and burns `N - 2q`, so
/// `tip = deposit - burn + (N mod 4)`. From these two events `N mod 4` is only known to have the
/// burn's parity: the smaller choice that leaves a tip of 0 or more is taken (a tip is never
/// negative), so a tip can be off by at most 2 attos when the network fee is not a multiple of
/// 4 attos (never seen on mainnet: costs are multiples of the cost-unit and storage prices).
/// No fee payment means no shares.
///
/// # Errors
/// A fee whose finalization events are missing or do not decode.
pub fn network_fee_shares(
    receipt: &LedgerTransactionReceipt,
) -> Result<(Decimal, Decimal), FeeError> {
    let Some((deposit, burn)) = finalization(receipt)? else {
        return Ok((Decimal::ZERO, Decimal::ZERO));
    };
    #[expect(clippy::arithmetic_side_effects, reason = "divided by two")]
    let parity = if burn.attos() % I192::from(2) == I192::ZERO {
        Decimal::ZERO
    } else {
        Decimal::from_attos(I192::ONE)
    };
    let low = deposit
        .checked_sub(burn)
        .and_then(|t| t.checked_add(parity))
        .ok_or(FeeError::Overflow)?;
    let tip = if low.is_negative() {
        low.checked_add(Decimal::from_attos(I192::from(2)))
            .ok_or(FeeError::Overflow)?
    } else {
        low
    };
    let distributed = deposit.checked_sub(tip).ok_or(FeeError::Overflow)?;
    if tip.is_negative() || distributed.is_negative() {
        return Err(FeeError::Negative);
    }
    Ok((distributed, tip))
}

/// The XRD a transaction paid in all (execution, finalization, storage, royalties and tip):
/// the sum of the `PayFeeEvent`s its fee vaults emitted. Only events of a fungible vault's main
/// module count, so a package emitting an event of the same name changes nothing.
///
/// # Errors
/// A fee event that does not decode, or an overflowing sum.
pub fn fee_paid(receipt: &LedgerTransactionReceipt) -> Result<Decimal, FeeError> {
    paying_vaults(receipt)?
        .values()
        .try_fold(Decimal::ZERO, |sum, paid| sum.checked_add(*paid))
        .ok_or(FeeError::Overflow)
}

/// The tip a transaction paid (see [`network_fee_shares`]).
///
/// # Errors
/// A fee whose finalization events are missing or do not decode.
pub fn tip_paid(receipt: &LedgerTransactionReceipt) -> Result<Decimal, FeeError> {
    network_fee_shares(receipt).map(|(_, tip)| tip)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fuzz_tests;
