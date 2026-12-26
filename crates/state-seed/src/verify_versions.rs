//! Re-dating seeded rows against the receipts: balances and locations whose state-tree write is
//! only a rewrite move back to their last real change (see `receipt_pass`).

use std::collections::{BTreeMap, HashSet};

use radix_common::prelude::NodeId;
use radixd_index_store::{
    Row, Store, Table, decode_nf_location, decode_node_entry_key, decode_vault_balance,
    nf_location_value, vault_balance_value,
};
use radixd_ingest::{burned_ids, vault_balance_written, vault_id_changes};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::chunked::{Chunked, pieces};
use crate::history::VersionedBalance;
use crate::node_db::NodeDb;
use crate::pending::{Pending, PendingTag, Spill};
use crate::receipt_pass::{Source, Wanted};
use crate::rules::SeedError;
use crate::{SeedFailure, SeedReport, decoded_receipt};

/// A row as a check needs it, with the version that dates it.
type Read<T> = fn(Row) -> Result<(u64, T), SeedFailure>;

/// Hands `check` every version that dates rows of `table`, with its receipt and those rows, as
/// `read` gives each with its version; each receipt is read once per piece of the table. Returns how many rows
/// are dated at a version whose receipt the node no longer has.
fn each_version<T>(
    node: &NodeDb,
    store: &Store,
    table: Table,
    read: Read<T>,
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

/// Rows whose leaf is only a rewrite, until the receipt that dates them, and the rows dated.
struct Rewritten<'s, V> {
    pending: Pending<'s, V>,
    out: Chunked<'s>,
}

impl<'s, V: Spill> Rewritten<'s, V> {
    /// Checks every row of `table`, as `read` gives it, against the receipt at its version: the
    /// ones `leave` keeps, which that receipt does not date, wait under `tag` as `wait` gives
    /// them. Gives too how many rows their receipt dates, and how many have none.
    fn settle<T>(
        from: Source<'_, 's>,
        (tag, table): (PendingTag, Table),
        read: Read<T>,
        leave: fn(u64, &LedgerTransactionReceipt, &mut Vec<T>) -> Result<(), SeedFailure>,
        wait: fn(u64, T) -> (Vec<u8>, V),
    ) -> Result<(Self, u64, u64), SeedFailure> {
        let Source {
            node,
            store,
            budget,
        } = from;
        let mut pending = Pending::new(store, budget, tag)?;
        let mut dated = 0;
        let missing = each_version(node, store, table, read, |version, receipt, mut rows| {
            let all = rows.len();
            leave(version, receipt, &mut rows)?;
            dated += (all - rows.len()) as u64;
            for row in rows {
                let (key, row) = wait(version, row);
                pending.insert(key, row)?;
            }
            Ok(())
        })?;
        let out = Chunked::new(store);
        Ok((Self { pending, out }, dated, missing))
    }

    /// Ends the wait: how many rows no receipt dated, which keep their leaf's version.
    fn finish(mut self) -> Result<u64, SeedFailure> {
        let left = self.pending.len();
        self.pending.clear()?;
        self.out.flush()?;
        Ok(left)
    }
}

/// Vaults whose balance's leaf is only a rewrite, until the receipt of its last real change.
pub(super) struct Balances<'s>(Rewritten<'s, VersionedBalance>);

impl<'s> Balances<'s> {
    /// Checks every seeded balance version against the receipt at that version (each receipt read
    /// once); the ones that are only a rewrite wait.
    pub(super) fn settle(
        from: Source<'_, 's>,
        report: &mut SeedReport,
    ) -> Result<Self, SeedFailure> {
        let (rows, dated, missing) = Rewritten::settle(
            from,
            (PendingTag::Balance, Table::VaultBalance),
            seeded_balance,
            |_, receipt, vaults| {
                vaults.retain(|(vault, _)| !vault_balance_written(receipt, vault));
                Ok(())
            },
            |version, (vault, attos)| (vault.as_bytes().to_vec(), (version, attos)),
        )?;
        report.balance_versions_confirmed += dated;
        report.balance_versions_unverifiable += missing;
        Ok(Self(rows))
    }

    pub(super) fn want(&mut self, wanted: &mut Wanted) -> Result<(), SeedFailure> {
        self.0.pending.want(wanted)
    }

    /// The receipt at `version` changes the balance of `vaults`.
    pub(super) fn apply(
        &mut self,
        version: u64,
        vaults: &[NodeId],
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        for vault in vaults {
            let vault = vault.as_bytes();
            let dates = |(leaf, _): &VersionedBalance| *leaf > version;
            if let Some((_, attos)) = self.0.pending.take_if(vault, dates)? {
                report.balance_versions_corrected += 1;
                let value = vault_balance_value(attos, version);
                self.0
                    .out
                    .push((Table::VaultBalance, vault.to_vec(), value))?;
            }
        }
        Ok(())
    }

    pub(super) fn finish(self, report: &mut SeedReport) -> Result<(), SeedFailure> {
        report.balance_versions_unverifiable += self.0.finish()?;
        Ok(())
    }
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
pub(super) fn location_events(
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
    let (resource, id) = decode_node_entry_key(&key).ok_or_else(|| {
        SeedFailure::NodeLayout("an nf_location key shorter than a node id".into())
    })?;
    let event = match vault {
        Some(vault) => [b"D", &vault[..], id].concat(),
        None => [b"B", &resource[..], id].concat(),
    };
    Ok((version, (event, (key, vault))))
}

/// Ids whose location's leaf is only a rewrite, by the event that would confirm it, until the last
/// receipt that put the id there.
pub(super) struct Locations<'s>(Rewritten<'s, LocationPending>);

impl<'s> Locations<'s> {
    /// Checks every seeded location version against the receipt at that version; the ones that
    /// are only a rewrite of the leaf wait.
    pub(super) fn settle(
        from: Source<'_, 's>,
        report: &mut SeedReport,
    ) -> Result<Self, SeedFailure> {
        let (rows, dated, missing) = Rewritten::settle(
            from,
            (PendingTag::Location, Table::NfLocation),
            seeded_location,
            |version, receipt, ids| {
                let events = location_events(receipt, version)?;
                ids.retain(|(event, _)| !events.contains(event));
                Ok(())
            },
            |version, (event, row)| (event, LocationPending(version, row)),
        )?;
        report.location_versions_confirmed += dated;
        report.location_versions_unverifiable += missing;
        Ok(Self(rows))
    }

    pub(super) fn want(&mut self, wanted: &mut Wanted) -> Result<(), SeedFailure> {
        self.0.pending.want(wanted)
    }

    /// The receipt at `version` holds `events` (see [`location_events`]).
    pub(super) fn apply(
        &mut self,
        version: u64,
        events: &[Vec<u8>],
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        for event in events {
            let dates = |LocationPending(leaf, _): &LocationPending| *leaf > version;
            let dated = self.0.pending.take_if(event, dates)?;
            if let Some(LocationPending(_, (key, vault))) = dated {
                report.location_versions_corrected += 1;
                let vault = vault.as_ref().map(|v| &v[..]);
                let value = nf_location_value(version, vault);
                self.0.out.push((Table::NfLocation, key, value))?;
            }
        }
        Ok(())
    }

    pub(super) fn finish(self, report: &mut SeedReport) -> Result<(), SeedFailure> {
        report.location_versions_unverifiable += self.0.finish()?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "verify_versions_tests.rs"]
mod tests;
