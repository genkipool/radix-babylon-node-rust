//! Accounts' resource preferences and authorized depositors: two key-value collections of the
//! account blueprint (its partitions 66 and 67), each value single-versioned. A resource
//! preference is keyed by a `ResourceAddress` and holds a `ResourcePreference`; an authorized
//! depositor is keyed by a `ResourceOrNonFungible` badge and holds `()`.
//!
//! The Gateway's `AccountResourcePreferenceRulesProcessor` and
//! `AccountAuthorizedDepositorsProcessor` are the rule: they see upserted entries only (a
//! substate deleted outright is not a write to them), keep a write without a value as the
//! entry's removal, and list an account's entries by their last write, newest first (the later
//! write in a transaction first).

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::ChangeError;
use crate::metadata::metadata_entry;

/// The account's resource preferences (`AccountCollection::ResourcePreferenceKeyValue`).
pub const RESOURCE_PREFERENCES_PARTITION: u8 = 66;
/// The account's authorized depositors (`AccountCollection::AuthorizedDepositorKeyValue`).
pub const AUTHORIZED_DEPOSITORS_PARTITION: u8 = 67;

/// Whether a node is a global account (pre-allocated or not).
#[must_use]
pub fn is_account(node: &NodeId) -> bool {
    matches!(
        node.entity_type(),
        Some(
            EntityType::GlobalAccount
                | EntityType::GlobalPreallocatedSecp256k1Account
                | EntityType::GlobalPreallocatedEd25519Account
        )
    )
}

/// One write to an account's resource preference or authorized depositor, from a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRuleWrite {
    pub account: NodeId,
    /// [`RESOURCE_PREFERENCES_PARTITION`] or [`AUTHORIZED_DEPOSITORS_PARTITION`].
    pub partition: u8,
    /// The entry's key as stored (its SBOR, with the prefix).
    pub key: Vec<u8>,
    /// The value after the write (SBOR with its prefix, the version wrapper taken off);
    /// `None` when the entry was removed.
    pub value: Option<Vec<u8>>,
    pub locked: bool,
    /// The entry's substate was created by this write.
    pub created: bool,
}

/// What one transaction wrote to accounts' resource preferences and authorized depositors, in
/// the receipt's order. Deletions of a whole substate are left out, as the Gateway leaves them
/// out.
///
/// # Errors
/// An entry whose key is not a map key, or whose value is not a single-versioned entry.
pub fn account_rule_writes(
    receipt: &LedgerTransactionReceipt,
) -> Result<Vec<AccountRuleWrite>, ChangeError> {
    let mut out = Vec::new();
    for (account, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if !is_account(account) {
            continue;
        }
        for partition in [
            RESOURCE_PREFERENCES_PARTITION,
            AUTHORIZED_DEPOSITORS_PARTITION,
        ] {
            let Some(entries) = partitions.get(&PartitionNumber(partition)) else {
                continue;
            };
            let bad = || ChangeError::UndecodableId(*account);
            for (key, change) in entries {
                let SubstateKey::Map(key) = key else {
                    return Err(bad());
                };
                let (new, created) = match change {
                    SubstateChangeAction::Create { new } => (new, true),
                    SubstateChangeAction::Update { new, .. } => (new, false),
                    SubstateChangeAction::Delete { .. } => continue,
                };
                let (value, locked) = metadata_entry(new).map_err(|_| bad())?;
                out.push(AccountRuleWrite {
                    account: *account,
                    partition,
                    key: key.clone(),
                    value,
                    locked,
                    created,
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "account_rules_tests.rs"]
pub(crate) mod tests;
