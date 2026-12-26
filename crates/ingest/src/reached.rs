//! Which global entities a transaction reached: those whose substates it wrote, those that
//! emitted events and those whose vaults something entered or left. The Gateway's
//! `AffectedGlobalEntitiesProcessor`, `GlobalEventEmitterProcessor` and
//! `EventLedgerTransactionMarkerProcessor`. What a node an entity owns does counts as the
//! entity's.

use std::collections::BTreeSet;

use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::{Ancestry, ChangeError, DEPOSIT_EVENT};

const WITHDRAW_EVENT: &str = "WithdrawEvent";

/// Deposits or withdrawals of one resource in one global entity's vaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct VaultMovement {
    /// Into the vaults, not out of them.
    pub deposit: bool,
    /// The vaults' global owner.
    pub owner: NodeId,
    /// What they hold.
    pub resource: NodeId,
}

fn root_of(node: &NodeId, ancestry: &Ancestry) -> Result<NodeId, ChangeError> {
    ancestry
        .global_root(node)
        .ok_or(ChangeError::UnknownOwner(*node))
}

/// The global entities with a substate written or deleted, their own or a node's they own.
///
/// # Errors
/// [`ChangeError::UnknownOwner`] for a node whose global owner is not known.
pub fn affected_entities(
    receipt: &LedgerTransactionReceipt,
    ancestry: &Ancestry,
) -> Result<BTreeSet<NodeId>, ChangeError> {
    let changes = &receipt.state_changes.substate_level_changes.by_node_id;
    changes
        .iter()
        .filter(|(_, partitions)| partitions.values().any(|keys| !keys.is_empty()))
        .map(|(node, _)| root_of(node, ancestry))
        .collect()
}

/// The global entities that emitted an event, themselves or through a node they own; a function's
/// events are its package's.
///
/// # Errors
/// [`ChangeError::UnknownOwner`] for an emitter whose global owner is not known.
pub fn event_emitters(
    receipt: &LedgerTransactionReceipt,
    ancestry: &Ancestry,
) -> Result<BTreeSet<NodeId>, ChangeError> {
    let events = receipt.application_events.iter();
    events
        .map(|event| match &event.type_id.0 {
            Emitter::Function(blueprint) => Ok(blueprint.package_address.into_node_id()),
            Emitter::Method(node, _) => root_of(node, ancestry),
        })
        .collect()
}

/// The deposits and withdrawals vaults announced, of any amount: fungible or not, fees' too.
///
/// # Errors
/// [`ChangeError`] for a vault whose global owner or resource is not known.
pub fn vault_movements(
    receipt: &LedgerTransactionReceipt,
    ancestry: &Ancestry,
) -> Result<BTreeSet<VaultMovement>, ChangeError> {
    let mut out = BTreeSet::new();
    for event in &receipt.application_events {
        let Emitter::Method(vault, ModuleId::Main) = &event.type_id.0 else {
            continue;
        };
        let deposit = event.type_id.1 == DEPOSIT_EVENT;
        if !vault.is_internal_vault() || !(deposit || event.type_id.1 == WITHDRAW_EVENT) {
            continue;
        }
        out.insert(VaultMovement {
            deposit,
            owner: root_of(vault, ancestry)?,
            resource: ancestry
                .resource_of(vault)
                .ok_or(ChangeError::UnknownResource(*vault))?,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "reached_tests.rs"]
mod tests;
