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
use crate::node_db::NodeDb;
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

fn kv_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    Ok(kv_writes(r)?
        .into_iter()
        .map(|w| ([w.store.as_bytes(), &w.key[..]].concat(), w.created))
        .collect())
}

fn metadata_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    Ok(metadata_writes(r)?
        .into_iter()
        .map(|w| ([w.entity.as_bytes(), &w.key[..]].concat(), w.created))
        .collect())
}

/// One partition's writes to accounts' rules, each as a "creation" (see the module's notes).
fn rule_writes(r: &LedgerTransactionReceipt, partition: u8) -> Writes {
    Ok(account_rule_writes(r)?
        .into_iter()
        .filter(|w| w.partition == partition)
        .map(|w| ([w.account.as_bytes(), &w.key[..]].concat(), true))
        .collect())
}

fn preference_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    rule_writes(r, RESOURCE_PREFERENCES_PARTITION)
}

fn depositor_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    rule_writes(r, AUTHORIZED_DEPOSITORS_PARTITION)
}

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

/// One receipt's writes to `of`, node ‖ key → the write's place among the receipt's creating
/// writes (`None`: not a creation).
fn receipt_writes(
    of: &Collection,
    receipt: &LedgerTransactionReceipt,
    version: u64,
) -> Result<HashMap<Vec<u8>, Option<u32>>, SeedFailure> {
    let writes = (of.writes)(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    let mut place = 0u32;
    let mut out = HashMap::with_capacity(writes.len());
    for (key, created) in writes {
        let created = created.then(|| {
            place += 1;
            place - 1
        });
        out.insert(key, created);
    }
    Ok(out)
}

/// Applies one receipt at `version` to an entry's dating: a write at or below its leaf is its
/// last real write if none was found yet, and a creation gives its first sighting.
fn apply(dating: &mut Dating, version: u64, created: Option<u32>) {
    if version > dating.leaf {
        return;
    }
    if dating.last.is_none() {
        dating.last = Some(version);
    }
    if let Some(place) = created
        && dating.first.is_none()
    {
        dating.first = Some((version, place));
    }
}

/// One collection's entries still being dated, and what the seed did with it.
struct Dating1<'c> {
    of: &'c Collection,
    pending: HashMap<Vec<u8>, Dating>,
    tally: Dated,
}

/// Checks every seeded entry of key-value stores, metadata and accounts' rules against the
/// receipts (see the module's notes) and writes its rows. The receipts read back are read once
/// for all.
pub(super) fn verify_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    threads: usize,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let mut all = [
        settle_at_leaves(node, store, &KV, &mut out)?,
        settle_at_leaves(node, store, &METADATA, &mut out)?,
        settle_at_leaves(node, store, &RESOURCE_PREFERENCES, &mut out)?,
        settle_at_leaves(node, store, &AUTHORIZED_DEPOSITORS, &mut out)?,
    ];
    let read = scan_back(node, rewrite_scan, threads, &mut all)?;
    for one in &mut all {
        one.tally.scan_versions = read;
        if one.of.metadata_rules {
            date_at_creation(node, store, one)?;
        }
        for (key, dating) in std::mem::take(&mut one.pending) {
            let value = store.lookup(one.of.key, &key)?.ok_or_else(|| {
                SeedFailure::NodeLayout(format!("a {:?} row went missing", one.of.key))
            })?;
            write_entry(one.of, &key, &value, dating, &mut out, &mut one.tally)?;
        }
    }
    out.flush()?;
    let [kv, metadata, preferences, depositors] = all;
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
fn settle_at_leaves<'c>(
    node: &NodeDb,
    store: &Store,
    of: &'c Collection,
    out: &mut Chunked<'_>,
) -> Result<Dating1<'c>, SeedFailure> {
    let mut one = Dating1 {
        of,
        pending: HashMap::new(),
        tally: Dated::default(),
    };
    for piece in pieces(store, of.key) {
        let mut by_leaf: BTreeMap<u64, Vec<Row>> = BTreeMap::new();
        for (key, value) in piece? {
            let leaf = value
                .get(..8)
                .and_then(|v| <[u8; 8]>::try_from(v).ok())
                .map(u64::from_be_bytes)
                .ok_or_else(|| SeedFailure::NodeLayout(format!("a malformed {of:?} value")))?;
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
                    one.pending.insert(key, dating);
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
    all: &mut [Dating1<'_>],
) -> Result<u64, SeedFailure> {
    let top = all
        .iter()
        .flat_map(|one| one.pending.values().map(|d| d.leaf))
        .max();
    let Some(top) = top.filter(|_| rewrite_scan > 0) else {
        return Ok(0);
    };
    let mut open: usize = all.iter().map(|one| one.pending.len()).sum();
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
                    if let Some(dating) = one.pending.get_mut(&key) {
                        let was_open = dating.first.is_none();
                        apply(dating, version, created);
                        if was_open && dating.first.is_some() {
                            open -= 1;
                        }
                    }
                }
            }
            Ok(open == 0)
        },
    )
}

/// Pending entries of `one` still without a first sighting, looked for in the receipt that
/// created their entity (its `global_entity` row): see [`date_from_creations`].
fn date_at_creation(
    node: &NodeDb,
    store: &Store,
    one: &mut Dating1<'_>,
) -> Result<(), SeedFailure> {
    let found = date_from_creations(
        one.of,
        &mut one.pending,
        |entity| {
            store
                .lookup(Table::GlobalEntity, entity)?
                .map(|v| {
                    <[u8; 8]>::try_from(v.as_slice())
                        .map(u64::from_be_bytes)
                        .map_err(|_| {
                            SeedFailure::NodeLayout("a malformed global_entity value".into())
                        })
                })
                .transpose()
        },
        |version| decoded_receipt(node, version),
    )?;
    one.tally.first_seen_at_creation += found;
    Ok(())
}

/// Gives each pending entry without a first sighting the one its entity's creation receipt
/// holds, when that receipt (still kept, at or below the entry's leaf) creates the key: its
/// version and place. `created` gives an entity's creation version (the first 30 bytes of a
/// key), `receipt` a version's receipt; each receipt is read once. Gives how many were found.
fn date_from_creations(
    of: &Collection,
    pending: &mut HashMap<Vec<u8>, Dating>,
    mut created: impl FnMut(&[u8]) -> Result<Option<u64>, SeedFailure>,
    mut receipt: impl FnMut(u64) -> Result<Option<LedgerTransactionReceipt>, SeedFailure>,
) -> Result<u64, SeedFailure> {
    let mut by_creation: BTreeMap<u64, Vec<Vec<u8>>> = BTreeMap::new();
    for (key, dating) in pending.iter() {
        if dating.first.is_some() {
            continue;
        }
        let Some(entity) = key.get(..30) else {
            continue;
        };
        if let Some(version) = created(entity)? {
            by_creation.entry(version).or_default().push(key.clone());
        }
    }
    let mut found = 0u64;
    for (version, keys) in by_creation {
        let Some(receipt) = receipt(version)? else {
            continue;
        };
        let writes = receipt_writes(of, &receipt, version)?;
        for key in keys {
            if let (Some(Some(place)), Some(dating)) = (writes.get(&key), pending.get_mut(&key))
                && version <= dating.leaf
            {
                dating.first = Some((version, *place));
                found += 1;
            }
        }
    }
    Ok(found)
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
