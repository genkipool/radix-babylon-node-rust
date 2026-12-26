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
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::ChangeError;
use crate::metadata::metadata_entry;
use crate::partition::{changes_in, written};

/// A locker's account claims (`AccountLockerPartitionOffset::AccountClaimsKeyValue`).
pub const ACCOUNT_CLAIMS_PARTITION: u8 = 64;

/// An account's claim in a locker, created or rewritten by a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockerClaim {
    /// The account locker.
    pub locker: NodeId,
    /// The account that may claim.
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
    let partition = PartitionNumber(ACCOUNT_CLAIMS_PARTITION);
    for (locker, entries) in changes_in(receipt, EntityType::GlobalAccountLocker, partition) {
        for (key, change) in entries {
            let SubstateKey::Map(key) = key else {
                return Err(ChangeError::UndecodableId(*locker));
            };
            let Some(new) = written(change) else { continue };
            if let Some(claim) = locker_claim(*locker, key, new) {
                out.push(claim);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "lockers_tests.rs"]
mod tests;
