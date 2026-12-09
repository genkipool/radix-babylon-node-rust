//! Account lockers: what the Gateway's `AccountLockerProcessor` reads from a transaction.
//!
//! A locker (`GlobalAccountLocker`) keeps one collection, its account claims (partition 64, the
//! blueprint having no fields): each entry is keyed by an account (`Global<Account>`, a
//! reference) and holds, single-versioned, the key-value store of the account's vaults (an
//! `Own`). That store maps a `ResourceAddress` to a `Vault` (an `Own`).
//!
//! The Gateway sees upserted substates only: a claim's upsert is the entry's definition; a
//! write of a vault into an entry's store is a vault definition and a touch; a write of a
//! vault's balance, for a vault whose parent is such a store, is a touch.

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::ChangeError;
use crate::metadata::metadata_entry;

/// A locker's account claims (`AccountLockerPartitionOffset::AccountClaimsKeyValue`).
pub const ACCOUNT_CLAIMS_PARTITION: u8 = 64;
/// A vault's balance: field 0 of its main partition.
const VAULT_MAIN_PARTITION: u8 = 64;

/// An account's claim in a locker, created or rewritten by a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockerClaim {
    pub locker: NodeId,
    pub account: NodeId,
    /// The key-value store of the account's vaults in the locker.
    pub store: NodeId,
}

/// The node a value SBOR (with its prefix) owns, when it is an `Own`.
#[must_use]
pub fn owned_node(value: &[u8]) -> Option<NodeId> {
    match scrypto_decode::<ScryptoValue>(value).ok()? {
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Own(own),
        } => Some(own.0),
        _ => None,
    }
}

/// The node a value SBOR (with its prefix) references, when it is a `Reference`.
#[must_use]
pub fn referenced_node(value: &[u8]) -> Option<NodeId> {
    match scrypto_decode::<ScryptoValue>(value).ok()? {
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Reference(reference),
        } => Some(reference.0),
        _ => None,
    }
}

/// A claim from a locker's account-claims entry: its key (the account) and its value as stored
/// (the store, single-versioned). `None` for an entry without a value or not of that shape.
#[must_use]
pub fn locker_claim(locker: NodeId, key: &[u8], entry: &[u8]) -> Option<LockerClaim> {
    let account = referenced_node(key)?;
    let (value, _) = metadata_entry(entry).ok()?;
    let store = owned_node(&value?)?;
    Some(LockerClaim {
        locker,
        account,
        store,
    })
}

/// The claims one transaction created or rewrote, in the receipt's order.
///
/// # Errors
/// A claims entry whose key is not a map key.
pub fn locker_claims(receipt: &LedgerTransactionReceipt) -> Result<Vec<LockerClaim>, ChangeError> {
    let mut out = Vec::new();
    for (locker, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if locker.entity_type() != Some(EntityType::GlobalAccountLocker) {
            continue;
        }
        let Some(entries) = partitions.get(&PartitionNumber(ACCOUNT_CLAIMS_PARTITION)) else {
            continue;
        };
        for (key, change) in entries {
            let SubstateKey::Map(key) = key else {
                return Err(ChangeError::UndecodableId(*locker));
            };
            let new = match change {
                SubstateChangeAction::Create { new } | SubstateChangeAction::Update { new, .. } => {
                    new
                }
                SubstateChangeAction::Delete { .. } => continue,
            };
            if let Some(claim) = locker_claim(*locker, key, new) {
                out.push(claim);
            }
        }
    }
    Ok(out)
}

/// The vaults whose balance field a transaction created or updated, in the receipt's order.
#[must_use]
pub fn vault_balance_writes(receipt: &LedgerTransactionReceipt) -> Vec<NodeId> {
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .iter()
        .filter(|(node, _)| {
            matches!(
                node.entity_type(),
                Some(EntityType::InternalFungibleVault | EntityType::InternalNonFungibleVault)
            )
        })
        .filter(|(_, partitions)| {
            partitions
                .get(&PartitionNumber(VAULT_MAIN_PARTITION))
                .and_then(|fields| fields.get(&SubstateKey::Field(0)))
                .is_some_and(|c| !matches!(c, SubstateChangeAction::Delete { .. }))
        })
        .map(|(node, _)| *node)
        .collect()
}

#[cfg(test)]
#[path = "lockers_tests.rs"]
mod tests;
