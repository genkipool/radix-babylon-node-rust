//! From a ledger receipt (as the chain holds it) to what the indexes need. Pure functions: the
//! caller brings receipts already verified against the signed roots.

use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;
use radixd_ledger_types::LedgerTransactionReceipt;

mod balances;

pub use balances::{BalanceError, VaultChange, fungible_vault_changes, fungible_vault_deltas};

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
}

fn is_pay_fee(event: &radixd_ledger_types::ApplicationEvent) -> bool {
    matches!(&event.type_id.0, Emitter::Method(node, ModuleId::Main)
        if node.entity_type() == Some(EntityType::InternalFungibleVault))
        && event.type_id.1 == PAY_FEE_EVENT
}

fn amount_of(event: &radixd_ledger_types::ApplicationEvent) -> Result<Decimal, FeeError> {
    scrypto_decode::<AmountEvent>(&event.data)
        .map(|e| e.amount)
        .map_err(|_| FeeError::Undecodable)
}

/// The tip a transaction paid. Finalization (radix-engine `system_callback.rs`, `fee_summary.rs`)
/// deposits `tip + 2q` to the consensus manager (the proposer's tip and both 25 % shares of the
/// network fee `N`, `q = floor(N / 4)` in attos) and burns `N - 2q`, so
/// `tip = deposit - burn + (N mod 4)`. From these two events `N mod 4` is only known to have the
/// burn's parity; the smaller choice is taken, so a tip can be off by at most 2 attos when the
/// network fee is not a multiple of 4 attos (never seen on mainnet: costs are multiples of the
/// cost-unit and storage prices). No fee payment means no tip.
///
/// # Errors
/// A fee whose finalization events are missing or do not decode.
pub fn tip_paid(receipt: &LedgerTransactionReceipt) -> Result<Decimal, FeeError> {
    let events = &receipt.application_events;
    let Some(last_payment) = events.iter().rposition(is_pay_fee) else {
        return Ok(Decimal::ZERO);
    };
    let mut after = events[last_payment + 1..].iter();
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
    let parity = if burn.attos() % I192::from(2) == I192::ZERO {
        Decimal::ZERO
    } else {
        Decimal::from_attos(I192::ONE)
    };
    deposit
        .checked_sub(burn)
        .and_then(|t| t.checked_add(parity))
        .ok_or(FeeError::Overflow)
}

/// The XRD a transaction paid in all (execution, finalization, storage, royalties and tip):
/// the sum of the `PayFeeEvent`s its fee vaults emitted. Only events of a fungible vault's main
/// module count, so a package emitting an event of the same name changes nothing.
///
/// # Errors
/// A fee event that does not decode, or an overflowing sum.
pub fn fee_paid(receipt: &LedgerTransactionReceipt) -> Result<Decimal, FeeError> {
    let mut total = Decimal::ZERO;
    for event in &receipt.application_events {
        let Emitter::Method(node, ModuleId::Main) = &event.type_id.0 else {
            continue;
        };
        if event.type_id.1 != PAY_FEE_EVENT
            || node.entity_type() != Some(EntityType::InternalFungibleVault)
        {
            continue;
        }
        let paid: PayFeeEvent = scrypto_decode(&event.data).map_err(|_| FeeError::Undecodable)?;
        total = total.checked_add(paid.amount).ok_or(FeeError::Overflow)?;
    }
    Ok(total)
}

#[cfg(test)]
mod tests;
