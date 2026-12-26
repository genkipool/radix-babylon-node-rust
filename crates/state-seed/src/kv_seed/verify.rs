//! The check after the substate pass: each entry's leaf version against its receipt, then every
//! receipt back from the tip (see `receipt_pass`), then (metadata) its entity's creation.

use std::collections::BTreeMap;

use radixd_index_store::{Rows, Store, Table, decode_node_entry_key, decode_u64_value};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::collection::{AUTHORIZED_DEPOSITORS, Collection, KV, METADATA, RESOURCE_PREFERENCES};
use super::dating::{Dating, ReceiptWrites, apply, receipt_writes, write_entry};
use super::{Dated, Row};
use crate::chunked::{Chunked, pieces};
use crate::node_db::NodeDb;
use crate::pending::{Budget, Pending, PendingTag};
use crate::receipt_pass::{Source, Wanted};
use crate::{SeedFailure, SeedReport, decoded_receipt};

/// One collection's entries still being dated, and what the seed did with it.
struct CollectionDating<'c, 's> {
    of: &'c Collection,
    pending: Pending<'s, Dating>,
    tally: Dated,
}

/// One receipt's writes to one collection.
pub(crate) type EntryWrites = ReceiptWrites;

/// The collections, in the order of [`Entries`] and [`entry_writes`].
const COLLECTIONS: [&Collection; 4] = [
    &KV,
    &METADATA,
    &RESOURCE_PREFERENCES,
    &AUTHORIZED_DEPOSITORS,
];

/// What a receipt writes to each collection.
pub(crate) fn entry_writes(
    receipt: &LedgerTransactionReceipt,
    version: u64,
) -> Result<Vec<EntryWrites>, SeedFailure> {
    let of_each = COLLECTIONS.iter();
    of_each
        .map(|of| receipt_writes(of, receipt, version))
        .collect()
}

/// The entries of key-value stores, metadata and accounts' rules that the receipt at their leaf's
/// version did not settle.
pub(crate) struct Entries<'s> {
    all: [CollectionDating<'static, 's>; 4],
    out: Chunked<'s>,
}

impl<'s> Entries<'s> {
    /// Checks every seeded entry against the receipt at its leaf's version (see the module's
    /// notes), and writes the rows of those it settles.
    pub(crate) fn settle(from: Source<'_, 's>) -> Result<Self, SeedFailure> {
        let Source {
            node,
            store,
            budget,
        } = from;
        let mut out = Chunked::new(store);
        let [kv, metadata, preferences, depositors] = COLLECTIONS;
        let mut settle = |tag, of| {
            let pending = Pending::new(store, budget, tag)?;
            settle_at_leaves(node, store, of, pending, &mut out)
        };
        let all = [
            settle(PendingTag::DatingKv, kv)?,
            settle(PendingTag::DatingMetadata, metadata)?,
            settle(PendingTag::DatingResourcePreferences, preferences)?,
            settle(PendingTag::DatingAuthorizedDepositors, depositors)?,
        ];
        Ok(Self { all, out })
    }

    pub(crate) fn want(&mut self, wanted: &mut Wanted) -> Result<(), SeedFailure> {
        for one in &mut self.all {
            one.pending.want(wanted)?;
        }
        Ok(())
    }

    /// The receipt at `version` makes `writes` (see [`entry_writes`]).
    pub(crate) fn apply(
        &mut self,
        version: u64,
        writes: Vec<EntryWrites>,
    ) -> Result<(), SeedFailure> {
        for (one, writes) in self.all.iter_mut().zip(writes) {
            for (key, created) in writes {
                one.pending
                    .update(&key, |dating| apply(dating, version, created))?;
            }
        }
        Ok(())
    }

    /// Writes the rows of every entry left, as dated so far; metadata still without a first
    /// sighting is looked for in its entity's creation first.
    pub(crate) fn finish(
        self,
        from: Source<'_, '_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let Source {
            node,
            store,
            budget,
        } = from;
        let Self { mut all, mut out } = self;
        for one in &mut all {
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
        for (dated, checked) in [
            (&mut report.metadata, metadata.tally),
            (&mut report.resource_preferences, preferences.tally),
            (&mut report.authorized_depositors, depositors.tally),
        ] {
            *dated = Dated {
                entries: dated.entries,
                counts: dated.counts,
                ..checked
            };
        }
        Ok(())
    }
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
                    one.pending.insert(key, dating)?;
                }
            }
        }
    }
    Ok(one)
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
            decode_u64_value(&v)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed global_entity value".into()))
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
        let Some((entity, _)) = decode_node_entry_key(key) else {
            return Ok(());
        };
        match created(&entity)? {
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
