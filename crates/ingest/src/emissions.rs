//! Validators' emissions: what the Gateway's `ValidatorEmissionProcessor` reads from an epoch
//! change.
//!
//! At each epoch change the consensus manager applies an emission to every validator that was in
//! the concluded epoch's active set, and the validator emits a `ValidatorEmissionAppliedEvent`
//! (radix-engine `blueprints/consensus_manager/events/validator.rs`) with the proposals it made
//! and missed in that epoch.

use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;
use radixd_ledger_types::LedgerTransactionReceipt;

const EMISSION_APPLIED: &str = "ValidatorEmissionAppliedEvent";

/// The engine's event, mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct EmissionAppliedEvent {
    epoch: Epoch,
    starting_stake_pool_xrd: Decimal,
    stake_pool_added_xrd: Decimal,
    total_stake_unit_supply: Decimal,
    validator_fee_xrd: Decimal,
    proposals_made: u64,
    proposals_missed: u64,
}

/// A validator's part in an epoch it was active in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Emission {
    /// The validator.
    pub validator: NodeId,
    /// The concluded epoch.
    pub epoch: u64,
    /// Proposals it made in the epoch.
    pub made: u64,
    /// Proposals it missed in the epoch.
    pub missed: u64,
}

/// The emissions a transaction applied, in the receipt's order (none but at an epoch change).
///
/// # Errors
/// The validator whose emission event does not decode.
pub fn validator_emissions(receipt: &LedgerTransactionReceipt) -> Result<Vec<Emission>, NodeId> {
    let mut out = Vec::new();
    for event in &receipt.application_events {
        let Emitter::Method(validator, ModuleId::Main) = &event.type_id.0 else {
            continue;
        };
        if event.type_id.1 != EMISSION_APPLIED
            || validator.entity_type() != Some(EntityType::GlobalValidator)
        {
            continue;
        }
        let applied: EmissionAppliedEvent = scrypto_decode(&event.data).map_err(|_| *validator)?;
        out.push(Emission {
            validator: *validator,
            epoch: applied.epoch.number(),
            made: applied.proposals_made,
            missed: applied.proposals_missed,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "emissions_tests.rs"]
mod tests;
