//! Key-value stores, metadata and accounts' rules in the seed: each entry read from the node's
//! state, then dated by the receipts. All are map collections written the same way (see
//! [`Collection`]): key-value stores' entries (`kv_*` tables), entities' metadata
//! (`metadata_*` tables), and accounts' resource preferences and authorized depositors
//! (`resource_preference*` and `authorized_depositor*`), which the Gateway orders by their last
//! write instead of their first sighting: every write counts as a "creation" for them, so the
//! dating below gives their last write and its place among that transaction's writes.
//!
//! The state gives an entry's value and its leaf's version, its last write as the state tree
//! saw it; the tree also rewrites leaves whose value does not change, which the Gateway does not
//! count as an update. The substate pass writes each entry to `kv_key`, provisionally: the leaf's
//! version, an unknown place, and the entry. The check that follows reads the receipt at that
//! version: one writing the entry confirms it, and one creating it gives the key's first
//! sighting and its place among that transaction's new keys. Entries it does not settle are
//! looked for in the receipts read back from the tip, within the scan budget; a metadata key still
//! without a first sighting is then looked for in its entity's creation receipt. Then each
//! entry's `kv_key`, `kv_key_order` and `kv_entry` rows are written as found; metadata's order
//! rows list the keys one transaction defines by their storage hash, as the Gateway does.

use std::collections::{BTreeMap, HashMap};

use radix_common::prelude::NodeId;
use radixd_index_store::{
    MINT_PLACE_UNKNOWN, Table, kv_entry_value, nf_mint_order_key, nf_mint_value,
};
use radixd_ingest::{
    AUTHORIZED_DEPOSITORS_PARTITION, ChangeError, KV_ENTRIES_PARTITION, METADATA_PARTITION,
    RESOURCE_PREFERENCES_PARTITION, account_rule_writes, kv_writes, metadata_writes,
    storage_order_place,
};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::{
    Chunked, KvEntry, SeedError, SeedFailure, SeedReport, VaultFact, decoded_receipt, node_key,
    pieces,
};

mod dating;
pub(super) use dating::verify_versions;
use dating::*;

use crate::node_db::NodeDb;
use crate::pending::{Budget, Pending, PendingTag, Spill};

use radixd_index_store::Store;

/// A row: its key and value.
type Row = (Vec<u8>, Vec<u8>);

/// Length of a provisional `kv_key` value's head: version (8) and place (4).
const HEAD: usize = 12;

/// A map collection the seed reads and dates: its partition, its tables and how a receipt
/// writes to it.
#[derive(Debug)]
pub(super) struct Collection {
    pub(super) partition: u8,
    /// node ‖ key → first sighting (provisionally: leaf version, unknown place, and entry).
    pub(super) key: Table,
    pub(super) order: Table,
    pub(super) entry: Table,
    /// node ‖ version → its count of entries holding a value (none for accounts' rules).
    pub(super) count: Option<Table>,
    /// One receipt's writes, in its order: node ‖ key, and whether the write created it.
    pub(super) writes: fn(&LedgerTransactionReceipt) -> Writes,
    /// Metadata's rules (measured against the mainnet Gateway): the keys one transaction
    /// defines are listed by their storage hash, not by the receipt's order; and a key whose
    /// first sighting the scan back did not reach is looked for in its entity's creation.
    pub(super) metadata_rules: bool,
}

/// A receipt's writes to a collection: node ‖ key, and whether the write created it.
type Writes = Result<Vec<(Vec<u8>, bool)>, ChangeError>;

/// Key-value stores' entries.
pub(super) const KV: Collection = Collection {
    partition: KV_ENTRIES_PARTITION,
    key: Table::KvKey,
    order: Table::KvKeyOrder,
    entry: Table::KvEntry,
    count: Some(Table::KvCount),
    writes: kv_receipt_writes,
    metadata_rules: false,
};

/// Global entities' metadata entries.
pub(super) const METADATA: Collection = Collection {
    partition: METADATA_PARTITION,
    key: Table::MetadataKey,
    order: Table::MetadataKeyOrder,
    entry: Table::MetadataEntry,
    count: Some(Table::MetadataCount),
    writes: metadata_receipt_writes,
    metadata_rules: true,
};

/// Accounts' resource preferences.
pub(super) const RESOURCE_PREFERENCES: Collection = Collection {
    partition: RESOURCE_PREFERENCES_PARTITION,
    key: Table::ResourcePreference,
    order: Table::ResourcePreferenceOrder,
    entry: Table::ResourcePreferenceEntry,
    count: None,
    writes: preference_receipt_writes,
    metadata_rules: false,
};

/// Accounts' authorized depositors.
pub(super) const AUTHORIZED_DEPOSITORS: Collection = Collection {
    partition: AUTHORIZED_DEPOSITORS_PARTITION,
    key: Table::AuthorizedDepositor,
    order: Table::AuthorizedDepositorOrder,
    entry: Table::AuthorizedDepositorEntry,
    count: None,
    writes: depositor_receipt_writes,
    metadata_rules: false,
};

/// What the seed did with one collection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dated {
    /// Entries read (each at its leaf's version), and nodes holding at least one value (a
    /// count row at the tip).
    pub entries: u64,
    pub counts: u64,
    /// Entry versions (the leaf's last write) checked against the receipts: the receipt at the
    /// leaf's version writes the entry; moved back to the last receipt that did (read back);
    /// or left as is. Keys whose first sighting a receipt's creating write gave (with their
    /// place), and those left at their last write, place unknown; and the receipts read back.
    pub versions_confirmed: u64,
    pub versions_corrected: u64,
    pub versions_unverifiable: u64,
    pub first_seen_known: u64,
    pub first_seen_unknown: u64,
    pub scan_versions: u64,
    /// Of the known first sightings, those found in the entity's creation receipt after the
    /// scan back (metadata only).
    pub first_seen_at_creation: u64,
}

/// An entry as it stands, at its leaf's version, provisionally in the collection's key table
/// (see the module's notes); and its node's count of entries holding a value.
pub(super) fn entry_rows(
    node: &NodeDb,
    tip: u64,
    of: &Collection,
    KvEntry {
        store,
        key,
        sort,
        value,
        locked,
    }: KvEntry,
    counting: &mut Option<(NodeId, u64)>,
    out: &mut Chunked<'_>,
    tally: &mut Dated,
) -> Result<(), SeedFailure> {
    // A node's entries come together: its count is done when another node's begin.
    if counting.is_some_and(|(counted, _)| counted != store) {
        count_row(tip, of, counting.take(), out, tally)?;
    }
    counting.get_or_insert((store, 0)).1 += u64::from(value.is_some());
    tally.entries += 1;
    let leaf = node.upsert_version(tip, (node_key(&store), of.partition, sort))?;
    out.push((
        of.key,
        [store.as_bytes(), &key[..]].concat(),
        [
            nf_mint_value(leaf, MINT_PLACE_UNKNOWN),
            kv_entry_value(value.as_deref(), locked),
        ]
        .concat(),
    ))?;
    Ok(())
}

/// A node's count of entries holding a value, at the tip (none for a node with none: a count
/// is 0 until its first row).
pub(super) fn count_row(
    tip: u64,
    of: &Collection,
    count: Option<(NodeId, u64)>,
    out: &mut Chunked<'_>,
    tally: &mut Dated,
) -> Result<(), SeedFailure> {
    let (Some((store, count)), Some(table)) = (count.filter(|(_, c)| *c > 0), of.count) else {
        return Ok(());
    };
    tally.counts += 1;
    out.push((
        table,
        [store.as_bytes(), &tip.to_be_bytes()[..]].concat(),
        count.to_be_bytes().to_vec(),
    ))?;
    Ok(())
}

/// The node whose entries are being read in each collection, and its count of entries
/// holding a value so far (a node's entries come together in the node's substates).
#[derive(Debug, Default)]
pub(super) struct Counting {
    kv: Option<(NodeId, u64)>,
    metadata: Option<(NodeId, u64)>,
    /// Accounts' rules keep no count: their running node, unused.
    rules: Option<(NodeId, u64)>,
}

impl Counting {
    /// An entry of a map collection: a key-value store's, a metadata entry or an account's
    /// rule; any other fact is left alone.
    pub(super) fn entry(
        &mut self,
        at: (&NodeDb, u64),
        fact: VaultFact,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        match fact {
            VaultFact::Kv(entry) => self.kv(at, entry, out, report),
            VaultFact::Metadata(entry) => self.metadata(at, entry, out, report),
            VaultFact::AccountRule { partition, entry } => {
                self.account_rule(at, (partition, entry), out, report)
            }
            _ => Ok(()),
        }
    }

    /// A key-value store's entry ([`entry_rows`] of [`KV`]), counted in the report's `kv_*`.
    fn kv(
        &mut self,
        (node, tip): (&NodeDb, u64),
        entry: KvEntry,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let mut tally = Dated::default();
        entry_rows(node, tip, &KV, entry, &mut self.kv, out, &mut tally)?;
        report.kv_entries += tally.entries;
        report.kv_counts += tally.counts;
        Ok(())
    }

    /// A metadata entry ([`entry_rows`] of [`METADATA`]).
    fn metadata(
        &mut self,
        (node, tip): (&NodeDb, u64),
        entry: KvEntry,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        entry_rows(
            node,
            tip,
            &METADATA,
            entry,
            &mut self.metadata,
            out,
            &mut report.metadata,
        )
    }

    /// An account's resource preference or authorized depositor ([`entry_rows`] of
    /// [`RESOURCE_PREFERENCES`] or [`AUTHORIZED_DEPOSITORS`]).
    fn account_rule(
        &mut self,
        (node, tip): (&NodeDb, u64),
        (partition, entry): (u8, KvEntry),
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let (of, tally) = if partition == AUTHORIZED_DEPOSITORS_PARTITION {
            (&AUTHORIZED_DEPOSITORS, &mut report.authorized_depositors)
        } else {
            (&RESOURCE_PREFERENCES, &mut report.resource_preferences)
        };
        entry_rows(node, tip, of, entry, &mut self.rules, out, tally)
    }

    /// The last nodes' counts, once every substate is read.
    pub(super) fn finish(
        self,
        tip: u64,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let mut tally = Dated::default();
        count_row(tip, &KV, self.kv, out, &mut tally)?;
        report.kv_counts += tally.counts;
        count_row(tip, &METADATA, self.metadata, out, &mut report.metadata)
    }
}

/// What is known of an entry while it is checked: its leaf's version, its last real write, and
/// its key's first sighting and place.
#[derive(Debug, Clone, Copy)]
struct Dating {
    leaf: u64,
    last: Option<u64>,
    first: Option<(u64, u32)>,
}

/// An entry's final rows: its first sighting in the key and order tables (its last known
/// write, place unknown, when no creation was found) and its value in the entry table at its
/// last write (the leaf's when none was found).
fn write_entry(
    of: &Collection,
    key: &[u8],
    provisional: &[u8],
    dating: Dating,
    out: &mut Chunked<'_>,
    tally: &mut Dated,
) -> Result<(), SeedFailure> {
    let entry = provisional
        .get(HEAD..)
        .ok_or_else(|| SeedFailure::NodeLayout(format!("a malformed {:?} value", of.key)))?;
    let last = match dating.last {
        Some(last) if last == dating.leaf => {
            tally.versions_confirmed += 1;
            last
        }
        Some(last) => {
            tally.versions_corrected += 1;
            last
        }
        None => {
            tally.versions_unverifiable += 1;
            dating.leaf
        }
    };
    let (first, place) = match dating.first {
        Some(first) => {
            tally.first_seen_known += 1;
            first
        }
        None => {
            tally.first_seen_unknown += 1;
            (last, MINT_PLACE_UNKNOWN)
        }
    };
    let (node, item) = key.split_at_checked(30).ok_or_else(|| {
        SeedFailure::NodeLayout(format!("a {:?} key is not a node and a key", of.key))
    })?;
    out.push((of.key, key.to_vec(), nf_mint_value(first, place)))?;
    out.push((
        of.order,
        nf_mint_order_key(
            node,
            first,
            storage_order_place(
                if of.metadata_rules {
                    MINT_PLACE_UNKNOWN
                } else {
                    place
                },
                MINT_PLACE_UNKNOWN,
                item,
            ),
            item,
        ),
        Vec::new(),
    ))?;
    out.push((
        of.entry,
        [key, &last.to_be_bytes()[..]].concat(),
        entry.to_vec(),
    ))?;
    Ok(())
}

#[cfg(test)]
#[path = "kv_seed_tests.rs"]
mod tests;
