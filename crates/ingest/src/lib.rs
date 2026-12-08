//! From a ledger receipt (as the chain holds it) to what the indexes need. Pure functions: the
//! caller brings receipts already verified against the signed roots.

use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;
use radixd_ledger_types::LedgerTransactionReceipt;

/// The event a fungible vault emits when it pays a fee at finalization (radix-engine
/// `blueprints/resource/events/fungible_vault.rs`), mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct PayFeeEvent {
    amount: Decimal,
}

const PAY_FEE_EVENT: &str = "PayFeeEvent";

/// Why a fee cannot be derived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeeError {
    /// A fee event whose data does not decode.
    Undecodable,
    /// The sum does not fit a `Decimal`.
    Overflow,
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
