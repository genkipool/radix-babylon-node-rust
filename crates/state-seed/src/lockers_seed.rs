//! Account lockers in the seed. The substates pass gives each claim (dated by its leaf: a claim
//! is written once, when the account's first vault is stored); once the key-value stores are
//! seeded and dated, this pass reads each entry's store back: every vault in it, dated by the
//! key's first sighting (a locker writes a vault into its store once), and the entry's touches,
//! which a node's state only shows from the last writes: the store's writes and each vault's
//! last balance change. Earlier touches are not in the node's state.

use std::collections::BTreeSet;

use radix_common::prelude::NodeId;
use radixd_index_store::{Store, Table, decode_first_seen, decode_kv_entry, decode_vault_balance};
use radixd_ingest::{ACCOUNT_CLAIMS_PARTITION, LockerClaim, owned_node, referenced_node};

use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::{SeedRow, node_key};
use crate::{SeedFailure, SeedReport};

/// A claim's rows: its entry, dated `created`, and its store's owner.
#[must_use]
pub(crate) fn claim_rows(claim: &LockerClaim, created: u64) -> [SeedRow; 2] {
    let pair = [claim.locker.as_bytes(), claim.account.as_bytes()].concat();
    [
        (
            Table::LockerEntry,
            pair.clone(),
            [&created.to_be_bytes()[..], claim.store.as_bytes()].concat(),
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
        let Some(kv) = value
            .get(8..8 + NodeId::LENGTH)
            .and_then(|b| b.try_into().ok())
            .map(NodeId)
        else {
            continue;
        };
        let mut touches = BTreeSet::new();
        for (key_row, first_seen) in store.scan_prefix(Table::KvKey, kv.as_bytes())? {
            let Some(key) = key_row.get(NodeId::LENGTH..) else {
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
                [&pair[..], &first.to_be_bytes(), &place.to_be_bytes()].concat(),
                [resource.as_bytes(), vault.as_bytes()].concat(),
            ))?;
            out.push((Table::LockerOf, vault.as_bytes().to_vec(), pair.clone()))?;
            report.locker_vaults += 1;
            for (k, _) in &writes {
                if let Some(v) = k.get(key_row.len()..).and_then(|b| b.try_into().ok()) {
                    touches.insert(u64::from_be_bytes(v));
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
                [&pair[..], &version.to_be_bytes()].concat(),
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
