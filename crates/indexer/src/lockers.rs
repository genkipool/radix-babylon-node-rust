//! Account lockers, as the Gateway's `AccountLockerProcessor` keeps them: each (locker,
//! account) entry from its first claim, every write of a vault into the entry's store in the
//! order its vault definitions are read (newest first), and the versions that touched the
//! entry (a vault written into it, or a balance change of one of its vaults).

use std::collections::BTreeSet;

use radix_common::prelude::*;
use radixd_index_store::{Store, StoreError, Table};
use radixd_ingest::{KvWrite, locker_claims, owned_node, referenced_node, vault_balance_writes};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::IndexError;
use radixd_index_store::Batch;

/// A locker entry's key: locker (30) ‖ account (30).
pub type Pair = [u8; 2 * NodeId::LENGTH];

/// The index reads entries back by this same key (`radixd-api-compat`).
#[must_use]
pub fn locker_pair(locker: &NodeId, account: &NodeId) -> Pair {
    let mut out = [0; 2 * NodeId::LENGTH];
    out[..NodeId::LENGTH].copy_from_slice(locker.as_bytes());
    out[NodeId::LENGTH..].copy_from_slice(account.as_bytes());
    out
}

/// What this stretch learned of lockers, ahead of the store.
#[derive(Debug, Default)]
pub(super) struct Lockers {
    /// Entries whose first claim this stretch wrote.
    entries: HashSet<Pair>,
    /// Entries' stores and vaults (see [`Table::LockerOf`]) this stretch wrote.
    of: HashMap<NodeId, Pair>,
}

impl Lockers {
    fn entry_known(&self, store: Option<&Store>, key: &Pair, v: u64) -> Result<bool, IndexError> {
        if self.entries.contains(key) {
            return Ok(true);
        }
        let Some(store) = store else {
            return Ok(false);
        };
        Ok(store
            .lookup(Table::LockerEntry, key)
            .map_err(bad(v))?
            .is_some())
    }

    fn entry_of(
        &self,
        store: Option<&Store>,
        node: &NodeId,
        v: u64,
    ) -> Result<Option<Pair>, IndexError> {
        if let Some(found) = self.of.get(node) {
            return Ok(Some(*found));
        }
        let Some(store) = store else {
            return Ok(None);
        };
        match store
            .lookup(Table::LockerOf, node.as_bytes())
            .map_err(bad(v))?
        {
            None => Ok(None),
            Some(row) => row
                .as_slice()
                .try_into()
                .map(Some)
                .map_err(|_| IndexError::Store(v, "malformed locker_of row".into())),
        }
    }
}

fn bad(version: u64) -> impl Fn(StoreError) -> IndexError {
    move |e| IndexError::Store(version, format!("{e:?}"))
}

/// One transaction's claims, vault writes and touches. `kv` is the transaction's key-value
/// store writes, in the receipt's order.
pub(super) fn index_lockers(
    batch: &mut Batch,
    (version, receipt): (u64, &LedgerTransactionReceipt),
    kv: &[KvWrite],
    store: Option<&Store>,
    seen: &mut Lockers,
) -> Result<(), IndexError> {
    // The claims first: a new entry's store is written in the same transaction.
    for claim in locker_claims(receipt).map_err(|e| IndexError::Changes(version, e))? {
        let key = locker_pair(&claim.locker, &claim.account);
        // The Gateway keeps the first definition; a claim is not rewritten in practice.
        if !seen.entry_known(store, &key, version)? {
            batch.put(
                Table::LockerEntry,
                key.to_vec(),
                [&version.to_be_bytes()[..], claim.store.as_bytes()].concat(),
            );
            seen.entries.insert(key);
        }
        batch.put(
            Table::LockerOf,
            claim.store.as_bytes().to_vec(),
            key.to_vec(),
        );
        seen.of.insert(claim.store, key);
    }
    let mut touched = BTreeSet::new();
    let mut place = 0u32;
    for write in kv {
        let Some(value) = &write.value else {
            continue;
        };
        let Some(key) = seen.entry_of(store, &write.store, version)? else {
            continue;
        };
        let (Some(resource), Some(vault)) = (referenced_node(&write.key), owned_node(value)) else {
            continue;
        };
        batch.put(
            Table::LockerVault,
            [&key[..], &version.to_be_bytes(), &place.to_be_bytes()].concat(),
            [resource.as_bytes(), vault.as_bytes()].concat(),
        );
        place += 1;
        batch.put(Table::LockerOf, vault.as_bytes().to_vec(), key.to_vec());
        seen.of.insert(vault, key);
        touched.insert(key);
    }
    for vault in vault_balance_writes(receipt) {
        if let Some(key) = seen.entry_of(store, &vault, version)? {
            touched.insert(key);
        }
    }
    for key in touched {
        batch.put(
            Table::LockerTouch,
            [&key[..], &version.to_be_bytes()].concat(),
            Vec::new(),
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "lockers_tests.rs"]
mod tests;
