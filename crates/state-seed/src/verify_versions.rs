//! Re-dating seeded rows against the receipts: balances and locations whose state-tree write is
//! only a rewrite move back to their last real change.

use std::collections::{BTreeMap, HashSet};

use radix_common::prelude::NodeId;
use radixd_index_store::{
    Row, Store, Table, decode_nf_location, decode_vault_balance, nf_location_value,
    vault_balance_value,
};
use radixd_indexer::{RowError, stored_parent};
use radixd_ingest::{Climb, burned_ids, climb, is_account, vault_id_changes};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::chunked::{Chunked, pieces};
use crate::history::scan_for_changes;
use crate::node_db::NodeDb;
use crate::rules::{SeedError, balance_changed_in};
use crate::{SeedFailure, SeedReport, decoded_receipt};

use crate::pending::{Budget, Pending, PendingTag, Spill};

/// The global root of a node by the seeded `parent` rows; `None` when they do not tell it.
fn global_root(store: &Store, node: &NodeId) -> Result<Option<NodeId>, SeedFailure> {
    match climb(node, |n| stored_parent(store, n)) {
        Ok(Climb::Root(root)) => Ok(Some(root)),
        Ok(Climb::Unknown | Climb::TooDeep) | Err(RowError::Malformed) => Ok(None),
        Err(RowError::Store(e)) => Err(e.into()),
    }
}

/// The last version before `before` whose receipt changes `vault`'s balance, found through its
/// owning account's change index; `None` when nothing can tell.
fn last_real_change(
    node: &NodeDb,
    store: &Store,
    vault: &NodeId,
    before: u64,
) -> Result<Option<u64>, SeedFailure> {
    let Some(owner) = global_root(store, vault)? else {
        return Ok(None);
    };
    if !is_account(&owner) {
        return Ok(None);
    }
    // A missing receipt stops the walk with nothing found: what it held cannot be told.
    let mut found = None;
    node.account_changes_before(owner.as_bytes(), before, |version| {
        match decoded_receipt(node, version)? {
            None => Ok(true),
            Some(receipt) if balance_changed_in(&receipt, vault) => {
                found = Some(version);
                Ok(true)
            }
            Some(_) => Ok(false),
        }
    })?;
    Ok(found)
}

/// Hands `check` every version that dates rows of `table`, with its receipt and those rows, as
/// `read` gives each with its version; each receipt is read once per piece of the table. Returns how many rows
/// are dated at a version whose receipt the node no longer has.
fn each_version<T>(
    node: &NodeDb,
    store: &Store,
    table: Table,
    read: fn(Row) -> Result<(u64, T), SeedFailure>,
    mut check: impl FnMut(u64, &LedgerTransactionReceipt, Vec<T>) -> Result<(), SeedFailure>,
) -> Result<u64, SeedFailure> {
    let mut missing = 0;
    for piece in pieces(store, table) {
        let mut by_version: BTreeMap<u64, Vec<T>> = BTreeMap::new();
        for row in piece? {
            let (version, row) = read(row)?;
            by_version.entry(version).or_default().push(row);
        }
        for (version, rows) in by_version {
            match decoded_receipt(node, version)? {
                Some(receipt) => check(version, &receipt, rows)?,
                None => missing += rows.len() as u64,
            }
        }
    }
    Ok(missing)
}

/// A seeded balance: the version that dates it, and (vault, attos).
fn seeded_balance((vault, value): Row) -> Result<(u64, (NodeId, [u8; 24])), SeedFailure> {
    let vault = vault
        .try_into()
        .map_err(|_| SeedFailure::NodeLayout("a vault_balance key is not a node id".into()))?;
    let (attos, version) = decode_vault_balance(&value)
        .ok_or_else(|| SeedFailure::NodeLayout("a malformed vault_balance value".into()))?;
    Ok((version, (NodeId(vault), attos)))
}

/// Checks every seeded balance version against the receipt at that version (each receipt read
/// once), and moves the ones that are only a rewrite back to the last real change.
pub(super) fn verify_balance_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    budget: &Budget,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut unindexed = Pending::new(store, budget, PendingTag::Balance)?;
    let mut top = None;
    let mut out = Chunked::new(store);
    report.balance_versions_unverifiable += each_version(
        node,
        store,
        Table::VaultBalance,
        seeded_balance,
        |version, receipt, vaults| {
            for (vault, attos) in vaults {
                if balance_changed_in(receipt, &vault) {
                    report.balance_versions_confirmed += 1;
                    continue;
                }
                match last_real_change(node, store, &vault, version)? {
                    Some(real) => {
                        report.balance_versions_corrected += 1;
                        out.push((
                            Table::VaultBalance,
                            vault.as_bytes().to_vec(),
                            vault_balance_value(attos, real),
                        ))?;
                    }
                    None => {
                        top = top.max(Some(version));
                        unindexed.insert(vault.as_bytes().to_vec(), (version, attos))?;
                    }
                }
            }
            Ok(())
        },
    )?;
    let mut found = 0u64;
    let read = scan_for_changes(
        node,
        &mut unindexed,
        (top, rewrite_scan),
        |vault, (real, attos)| {
            found += 1;
            out.push((
                Table::VaultBalance,
                vault.as_bytes().to_vec(),
                vault_balance_value(attos, real),
            ))?;
            Ok(())
        },
    )?;
    report.rewrite_scan_versions = read;
    report.balance_versions_found_by_scan = found;
    report.balance_versions_corrected += found;
    report.balance_versions_unverifiable += unindexed.len();
    unindexed.clear()?;
    out.flush()?;
    Ok(())
}

/// A location row being checked: its key and the vault it names (`None`: burned).
pub(super) type Location = (Vec<u8>, Option<[u8; 30]>);

/// A location row waiting for the receipt that put its id there: the version it was seeded at
/// and the row.
pub(super) struct LocationPending(pub(super) u64, pub(super) Location);

impl Spill for LocationPending {
    /// version (8) ‖ 0, or 1 ‖ vault (30) ‖ the row's key.
    fn to_bytes(&self) -> Vec<u8> {
        let Self(version, (key, vault)) = self;
        let vault = match vault {
            Some(vault) => [&[1][..], vault].concat(),
            None => vec![0],
        };
        [&version.to_be_bytes()[..], &vault, key].concat()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let version = u64::from_be_bytes(bytes.get(..8)?.try_into().ok()?);
        let (vault, key) = match bytes.get(8)? {
            0 => (None, bytes.get(9..)?),
            1 => (Some(bytes.get(9..39)?.try_into().ok()?), bytes.get(39..)?),
            _ => return None,
        };
        Some(Self(version, (key.to_vec(), vault)))
    }
}

/// What a receipt does to ids' locations, one key per event: `D` ‖ vault ‖ id for an id
/// deposited into a vault, `B` ‖ resource ‖ id for a burn.
fn location_events(
    receipt: &LedgerTransactionReceipt,
    version: u64,
) -> Result<HashSet<Vec<u8>>, SeedFailure> {
    let bad = |e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}")));
    let mut out = HashSet::new();
    for change in vault_id_changes(receipt).map_err(bad)? {
        if change.deposited {
            out.insert([b"D", change.vault.as_bytes(), &change.key[..]].concat());
        }
    }
    for (resource, key) in burned_ids(receipt).map_err(bad)? {
        out.insert([b"B", resource.as_bytes(), &key[..]].concat());
    }
    Ok(out)
}

/// A seeded location: the version that dates it, and (the event that would confirm it, the row).
fn seeded_location((key, value): Row) -> Result<(u64, (Vec<u8>, Location)), SeedFailure> {
    let (version, vault) = decode_nf_location(&value)
        .ok_or_else(|| SeedFailure::NodeLayout("a malformed nf_location value".into()))?;
    let (resource, id) = key.split_at_checked(NodeId::LENGTH).ok_or_else(|| {
        SeedFailure::NodeLayout("an nf_location key shorter than a node id".into())
    })?;
    let event = match vault {
        Some(vault) => [b"D", &vault[..], id].concat(),
        None => [b"B", resource, id].concat(),
    };
    Ok((version, (event, (key, vault))))
}

/// Checks every seeded location version against the receipt at that version, and moves the
/// ones that are only a rewrite of the leaf back to the last receipt that put the id there.
pub(super) fn verify_location_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    budget: &Budget,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut pending = Pending::new(store, budget, PendingTag::Location)?;
    let mut top = None;
    report.location_versions_unverifiable += each_version(
        node,
        store,
        Table::NfLocation,
        seeded_location,
        |version, receipt, rows| {
            let events = location_events(receipt, version)?;
            for (event, location) in rows {
                if events.contains(&event) {
                    report.location_versions_confirmed += 1;
                } else {
                    top = top.max(Some(version));
                    pending.insert(event, LocationPending(version, location))?;
                }
            }
            Ok(())
        },
    )?;
    let mut out = Chunked::new(store);
    let mut read = 0u64;
    if let Some(top) = top.filter(|_| rewrite_scan > 0) {
        node.receipts_back(top, |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            read += 1;
            for event in location_events(&receipt, version)? {
                let found = pending
                    .update(&event, |LocationPending(rewrite, _)| *rewrite > version)?
                    .unwrap_or(false);
                if let Some(LocationPending(_, (key, vault))) =
                    found.then(|| pending.remove(&event)).transpose()?.flatten()
                {
                    report.location_versions_corrected += 1;
                    let vault = vault.as_ref().map(|v| &v[..]);
                    out.push((Table::NfLocation, key, nf_location_value(version, vault)))?;
                }
            }
            Ok(pending.is_empty() || read >= rewrite_scan)
        })?;
    }
    report.location_scan_versions = read;
    report.location_versions_unverifiable += pending.len();
    pending.clear()?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
#[path = "verify_versions_tests.rs"]
mod tests;
