//! The check after the substate pass: each entry's leaf version against its receipt, then the
//! receipts read back from the tip, then (metadata) its entity's creation.

use std::collections::BTreeMap;

use radixd_index_store::{Store, Table};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::collection::{AUTHORIZED_DEPOSITORS, Collection, KV, METADATA, RESOURCE_PREFERENCES};
use super::dating::{Dating, ReceiptWrites, apply, receipt_writes, write_entry};
use super::{Dated, Row};
use crate::chunked::{Chunked, pieces};
use crate::node_db::NodeDb;
use crate::pending::{Budget, Pending, PendingTag};
use crate::rules::SeedError;
use crate::{SeedFailure, SeedReport, decoded_receipt};

/// One collection's entries still being dated, and what the seed did with it.
struct CollectionDating<'c, 's> {
    of: &'c Collection,
    pending: Pending<'s, Dating>,
    /// The newest pending leaf: where the scan back starts.
    top: Option<u64>,
    tally: Dated,
}

/// Checks every seeded entry of key-value stores, metadata and accounts' rules against the
/// receipts (see the module's notes) and writes its rows. The receipts read back are read once
/// for all.
pub(crate) fn verify_versions(
    node: &NodeDb,
    store: &Store,
    (rewrite_scan, threads): (u64, usize),
    budget: &Budget,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let mut settle = |tag, of| {
        let pending = Pending::new(store, budget, tag)?;
        settle_at_leaves(node, store, of, pending, &mut out)
    };
    let mut all = [
        settle(PendingTag::DatingKv, &KV)?,
        settle(PendingTag::DatingMetadata, &METADATA)?,
        settle(PendingTag::DatingResourcePreferences, &RESOURCE_PREFERENCES)?,
        settle(
            PendingTag::DatingAuthorizedDepositors,
            &AUTHORIZED_DEPOSITORS,
        )?,
    ];
    let read = scan_back(node, rewrite_scan, threads, &mut all)?;
    for one in &mut all {
        one.tally.scan_versions = read;
        if one.of.metadata_rules {
            date_at_creation(node, store, budget, one)?;
        }
        let (of, tally) = (one.of, &mut one.tally);
        one.pending.drain(|key, dating| {
            let value = seeded_row(store, of, &key)?;
            write_entry(of, &key, &value, dating, &mut out, tally)
        })?;
    }
    let [kv, metadata, preferences, depositors] = all;
    out.flush()?;
    report.kv_versions_confirmed += kv.tally.versions_confirmed;
    report.kv_versions_corrected += kv.tally.versions_corrected;
    report.kv_versions_unverifiable += kv.tally.versions_unverifiable;
    report.kv_first_seen_known += kv.tally.first_seen_known;
    report.kv_first_seen_unknown += kv.tally.first_seen_unknown;
    report.kv_scan_versions = read;
    let entries = (report.metadata.entries, report.metadata.counts);
    report.metadata = Dated {
        entries: entries.0,
        counts: entries.1,
        ..metadata.tally
    };
    for (dated, checked) in [
        (&mut report.resource_preferences, preferences.tally),
        (&mut report.authorized_depositors, depositors.tally),
    ] {
        *dated = Dated {
            entries: dated.entries,
            counts: 0,
            ..checked
        };
    }
    Ok(())
}

/// Each seeded entry of `of` checked against the receipt at its leaf's version: settled there
/// (its rows written), left to the scan back, or, when that receipt is gone, written as is (the
/// node prunes receipts from the oldest up: none older is left either).
fn settle_at_leaves<'c, 's>(
    node: &NodeDb,
    store: &Store,
    of: &'c Collection,
    pending: Pending<'s, Dating>,
    out: &mut Chunked<'_>,
) -> Result<CollectionDating<'c, 's>, SeedFailure> {
    let mut one = CollectionDating {
        of,
        pending,
        top: None,
        tally: Dated::default(),
    };
    for piece in pieces(store, of.tables.key) {
        let mut by_leaf: BTreeMap<u64, Vec<Row>> = BTreeMap::new();
        for (key, value) in piece? {
            let leaf = value
                .get(..8)
                .and_then(|v| <[u8; 8]>::try_from(v).ok())
                .map(u64::from_be_bytes)
                .ok_or_else(|| {
                    SeedFailure::NodeLayout(format!("a malformed {:?} value", of.tables.key))
                })?;
            by_leaf.entry(leaf).or_default().push((key, value));
        }
        for (leaf, entries) in by_leaf {
            let writes = match decoded_receipt(node, leaf)? {
                Some(receipt) => Some(receipt_writes(of, &receipt, leaf)?),
                None => None,
            };
            for (key, value) in entries {
                let mut dating = Dating {
                    leaf,
                    last: None,
                    first: None,
                };
                if let Some(created) = writes.as_ref().and_then(|w| w.get(&key)) {
                    apply(&mut dating, leaf, *created);
                }
                let settled = dating.last.is_some() && dating.first.is_some();
                if settled || writes.is_none() {
                    write_entry(of, &key, &value, dating, out, &mut one.tally)?;
                } else {
                    one.top = one.top.max(Some(leaf));
                    one.pending.insert(key, dating)?;
                }
            }
        }
    }
    Ok(one)
}

/// Reads receipts back from the newest pending leaf, within `rewrite_scan`, applying each to
/// every collection's pending entries; stops once all have their first sighting. `threads`
/// decode receipts at once (see [`Receipts::back_parallel`]); they are applied newest first, as
/// one thread would. Gives the receipts read.
///
/// [`Receipts::back_parallel`]: crate::node_db::Receipts::back_parallel
fn scan_back(
    node: &NodeDb,
    rewrite_scan: u64,
    threads: usize,
    all: &mut [CollectionDating<'_, '_>],
) -> Result<u64, SeedFailure> {
    let top = all.iter().filter_map(|one| one.top).max();
    let Some(top) = top.filter(|_| rewrite_scan > 0) else {
        return Ok(0);
    };
    let mut open: u64 = all.iter().map(|one| one.pending.len()).sum();
    let collections: Vec<&Collection> = all.iter().map(|one| one.of).collect();
    node.receipts().back_parallel(
        top,
        rewrite_scan,
        threads,
        |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            let writes = collections
                .iter()
                .map(|of| receipt_writes(of, &receipt, version))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(writes.iter().any(|w| !w.is_empty()).then_some(writes))
        },
        |version, writes| {
            for (one, writes) in all.iter_mut().zip(writes) {
                if one.pending.is_empty() {
                    continue;
                }
                for (key, created) in writes {
                    let closed = one.pending.update(&key, |dating| {
                        let was_open = dating.first.is_none();
                        apply(dating, version, created);
                        was_open && dating.first.is_some()
                    })?;
                    if closed == Some(true) {
                        open -= 1;
                    }
                }
            }
            Ok(open == 0)
        },
    )
}

/// The provisional row this seed wrote for `key` in `of`'s table; one that is gone means the
/// index was changed under the seed.
fn seeded_row(store: &Store, of: &Collection, key: &[u8]) -> Result<Vec<u8>, SeedFailure> {
    store
        .lookup(of.tables.key, key)?
        .ok_or_else(|| SeedFailure::NodeLayout(format!("a {:?} row went missing", of.tables.key)))
}

/// The version that created `entity`, from the `global_entity` row this seed wrote.
fn creation_version(store: &Store, entity: &[u8]) -> Result<Option<u64>, SeedFailure> {
    store
        .lookup(Table::GlobalEntity, entity)?
        .map(|v| {
            <[u8; 8]>::try_from(v.as_slice())
                .map(u64::from_be_bytes)
                .map_err(|_| SeedFailure::NodeLayout("a malformed global_entity value".into()))
        })
        .transpose()
}

/// Pending entries of `one` still without a first sighting, looked for in the receipt that
/// created their entity (its `global_entity` row): see [`date_from_creations`].
fn date_at_creation(
    node: &NodeDb,
    store: &Store,
    budget: &Budget,
    one: &mut CollectionDating<'_, '_>,
) -> Result<(), SeedFailure> {
    let found = date_from_creations(
        one.of,
        &mut one.pending,
        Pending::new(store, budget, PendingTag::ByCreation)?,
        |entity| creation_version(store, entity),
        |version| decoded_receipt(node, version),
    )?;
    one.tally.first_seen_at_creation += found;
    Ok(())
}

/// Gives each pending entry without a first sighting the one its entity's creation receipt
/// holds, when that receipt (still kept, at or below the entry's leaf) creates the key: its
/// version and place. `created` gives an entity's creation version (the first 30 bytes of a
/// key), `receipt` a version's receipt. The entries to look up wait in `by_creation`, keyed by
/// creation version ‖ key, so the receipts are read in order and each at most twice (once for
/// the ones held in memory, once for the ones on disk). Gives how many were found.
pub(super) fn date_from_creations(
    of: &Collection,
    pending: &mut Pending<'_, Dating>,
    mut by_creation: Pending<'_, ()>,
    mut created: impl FnMut(&[u8]) -> Result<Option<u64>, SeedFailure>,
    mut receipt: impl FnMut(u64) -> Result<Option<LedgerTransactionReceipt>, SeedFailure>,
) -> Result<u64, SeedFailure> {
    pending.for_each(|key, dating| {
        if dating.first.is_some() {
            return Ok(());
        }
        let Some(entity) = key.get(..30) else {
            return Ok(());
        };
        match created(entity)? {
            Some(version) => by_creation.insert([&version.to_be_bytes()[..], key].concat(), ()),
            None => Ok(()),
        }
    })?;
    let mut found = 0u64;
    // The last receipt read (its version, and its writes unless it is pruned).
    let mut writes: Option<(u64, Option<ReceiptWrites>)> = None;
    by_creation.drain(|row, ()| {
        let (version, key) = row.split_at(8);
        let version = u64::from_be_bytes(version.try_into().unwrap_or_default());
        if writes.as_ref().is_none_or(|(at, _)| *at != version) {
            let read = match receipt(version)? {
                Some(r) => Some(receipt_writes(of, &r, version)?),
                None => None,
            };
            writes = Some((version, read));
        }
        let place = writes
            .as_ref()
            .and_then(|(_, w)| w.as_ref()?.get(key).copied().flatten());
        if let Some(place) = place {
            let dated = pending.update(key, |dating| {
                let dates = version <= dating.leaf;
                if dates {
                    dating.first = Some((version, place));
                }
                dates
            })?;
            if dated == Some(true) {
                found += 1;
            }
        }
        Ok(())
    })?;
    Ok(found)
}

#[cfg(test)]
#[path = "verify_tests.rs"]
mod tests;
