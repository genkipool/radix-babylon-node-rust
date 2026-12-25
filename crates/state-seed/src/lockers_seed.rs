//! Account lockers in the seed. The substates pass gives each claim (dated by its leaf: a claim
//! is written once, when the account's first vault is stored); once the key-value stores are
//! seeded and dated, this pass reads each entry's store back: every vault in it, dated by the
//! key's first sighting (a locker writes a vault into its store once), and the entry's touches,
//! which a node's state only shows from the last writes: the store's writes and each vault's
//! last balance change. Earlier touches are not in the node's state.

use std::collections::BTreeSet;

use radix_common::prelude::NodeId;
use radixd_index_store::{
    Rows, Store, Table, decode_first_seen, decode_kv_entry, decode_locker_entry,
    decode_node_entry_key, decode_vault_balance, decode_versioned_key, locker_entry_value,
    locker_vault_key, locker_vault_value, versioned_key,
};
use radixd_indexer::locker_pair;
use radixd_ingest::{ACCOUNT_CLAIMS_PARTITION, LockerClaim, owned_node, referenced_node};

use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::{SeedRow, node_key};
use crate::{SeedFailure, SeedReport};

/// A claim's rows: its entry, dated `created`, and its store's owner.
#[must_use]
pub(crate) fn claim_rows(claim: &LockerClaim, created: u64) -> [SeedRow; 2] {
    let pair = locker_pair(&claim.locker, &claim.account).to_vec();
    [
        (
            Table::LockerEntry,
            pair.clone(),
            locker_entry_value(created, claim.store.as_bytes()),
        ),
        (Table::LockerOf, claim.store.as_bytes().to_vec(), pair),
    ]
}

/// A claim read from the node's state: its rows, dated by its leaf (its creation).
///
/// # Errors
/// The node's or the store's.
pub(crate) fn claim(
    node: &NodeDb,
    tip: u64,
    (claim, sort): (&LockerClaim, Vec<u8>),
    out: &mut Chunked<'_>,
) -> Result<(), SeedFailure> {
    let created = node.upsert_version(
        tip,
        (node_key(&claim.locker), ACCOUNT_CLAIMS_PARTITION, sort),
    )?;
    for row in claim_rows(claim, created) {
        out.push(row)?;
    }
    Ok(())
}

/// Every locker entry's vaults and touches, from its store's seeded entries and its vaults'
/// balances.
///
/// # Errors
/// The store's.
pub(crate) fn write_lockers(store: &Store, report: &mut SeedReport) -> Result<(), SeedFailure> {
    let entries = store.scan_prefix(Table::LockerEntry, &[])?;
    let mut out = Chunked::new(store);
    for (pair, value) in entries {
        report.locker_entries += 1;
        let Some(kv) = decode_locker_entry(&value).map(|(_, kv)| NodeId(kv)) else {
            continue;
        };
        let mut touches = BTreeSet::new();
        for (key_row, first_seen) in store.scan_prefix(Table::KvKey, kv.as_bytes())? {
            let Some((_, key)) = decode_node_entry_key(&key_row) else {
                continue;
            };
            let Some((first, place)) = decode_first_seen(&first_seen) else {
                continue;
            };
            // The entry's rows (store ‖ key ‖ version): its writes, the last its value now.
            let writes: Vec<_> = store
                .scan_prefix(Table::KvEntry, &key_row)?
                .into_iter()
                .filter(|(k, _)| k.len() == key_row.len() + 8)
                .collect();
            let Some((_, last)) = writes.last() else {
                continue;
            };
            let vault = decode_kv_entry(last).and_then(|(v, _)| v.and_then(owned_node));
            let (Some(resource), Some(vault)) = (referenced_node(key), vault) else {
                continue;
            };
            out.push((
                Table::LockerVault,
                locker_vault_key(&pair, first, place),
                locker_vault_value(resource.as_bytes(), vault.as_bytes()),
            ))?;
            out.push((Table::LockerOf, vault.as_bytes().to_vec(), pair.clone()))?;
            report.locker_vaults += 1;
            for (k, _) in &writes {
                if let Some(v) = decode_versioned_key(k, &key_row) {
                    touches.insert(v);
                }
            }
            if let Some((_, updated)) = store
                .lookup(Table::VaultBalance, vault.as_bytes())?
                .as_deref()
                .and_then(decode_vault_balance)
            {
                touches.insert(updated);
            }
        }
        for version in touches {
            out.push((
                Table::LockerTouch,
                versioned_key(&pair, version),
                Vec::new(),
            ))?;
            report.locker_touches += 1;
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
#[path = "lockers_seed_tests.rs"]
mod tests;
