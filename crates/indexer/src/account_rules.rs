//! Accounts' resource preferences and authorized depositors, as the Gateway's
//! `AccountResourcePreferenceRulesProcessor` and `AccountAuthorizedDepositorsProcessor` keep
//! them: every write (a removal included) with its version and its place among the
//! transaction's writes, in the order table read newest first; each entry after each write;
//! and each entry's last write.

use radixd_index_store::{
    Batch, first_seen_order_key, first_seen_value, kv_entry_value, map_entry_key, node_entry_key,
};
use radixd_ingest::account_rule_writes;
use radixd_ledger_types::LedgerTransactionReceipt;

use super::IndexError;
use super::maps::account_rules_map;

/// One transaction's writes to accounts' resource preferences and authorized depositors.
pub(super) fn index_account_rules(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
) -> Result<(), IndexError> {
    let writes = account_rule_writes(receipt).map_err(|e| IndexError::Changes(version, e))?;
    for (place, write) in (0u32..).zip(writes) {
        let of = account_rules_map(write.partition);
        let account = write.node.as_bytes();
        let key = node_entry_key(account, &write.key);
        batch.put(of.key, key.clone(), first_seen_value(version, place));
        batch.put(
            of.order,
            first_seen_order_key(account, version, place, &write.key),
            Vec::new(),
        );
        batch.put(
            of.entry,
            map_entry_key(account, &write.key, version),
            kv_entry_value(write.value.as_deref(), write.locked),
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "account_rules_tests.rs"]
mod tests;
