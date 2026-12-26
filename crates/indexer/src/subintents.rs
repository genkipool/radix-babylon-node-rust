//! The subintents a transaction finalizes: the Gateway's `ledger_finalized_subintents`.

use radixd_index_store::subintent_value;
use radixd_ledger_types::{LedgerTransactionOutcome, Verified};

/// The `subintent` rows of a transaction: one for each of its subintents if it succeeded. One
/// that fails finalizes none, and they may still be committed by another.
pub(crate) fn finalized_subintents(transaction: &Verified) -> Vec<(Vec<u8>, Vec<u8>)> {
    if transaction.receipt.outcome != LedgerTransactionOutcome::Success {
        return Vec::new();
    }
    let Some(user) = transaction.hashes.as_user() else {
        return Vec::new();
    };
    let value = subintent_value(transaction.state_version, &user.transaction_intent_hash.0.0);
    user.non_root_subintent_hashes
        .iter()
        .map(|subintent| (subintent.0.to_vec(), value.clone()))
        .collect()
}

#[cfg(test)]
#[path = "subintents_tests.rs"]
pub(crate) mod tests;
