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
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::ChangeError;
use crate::map_writes::{Deletes, MapSource, MapWrite, map_writes};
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

/// Accounts' resource preferences, then authorized depositors: a removed substate is not a
/// write (the Gateway leaves it out), and entries are not counted.
const ACCOUNT_RULES: MapSource = MapSource {
    owner: is_account,
    partitions: &[
        RESOURCE_PREFERENCES_PARTITION,
        AUTHORIZED_DEPOSITORS_PARTITION,
    ],
    entry: metadata_entry,
    deletes: Deletes::Skip,
    counted: false,
};

/// What one transaction wrote to accounts' resource preferences and authorized depositors, in
/// the receipt's order: each value is the entry's without its version wrapper. Deletions of a
/// whole substate are left out, as the Gateway leaves them out.
///
/// # Errors
/// An entry whose key is not a map key, or whose value is not a single-versioned entry.
pub fn account_rule_writes(
    receipt: &LedgerTransactionReceipt,
) -> Result<Vec<MapWrite>, ChangeError> {
    map_writes(receipt, &ACCOUNT_RULES)
}

#[cfg(test)]
#[path = "account_rules_tests.rs"]
pub(crate) mod tests;
