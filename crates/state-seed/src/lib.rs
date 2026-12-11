//! Seeds the indexer's tables from the state a node already holds, so a new indexer starts
//! "healthy" at the node's tip instead of replaying the ledger from genesis (owner decision
//! 2026-12-08; the history before the seed comes from the Parquet export, F4).
//!
//! [`rules`] turns the node's rows into the indexer's rows without I/O; [`node_db`] reads the
//! node's RocksDB as a read-only secondary instance (the node keeps running); [`seed`] drives
//! both into a [`Store`].

pub mod node_db;
pub mod rules;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use radix_common::prelude::{EntityType, NodeId, ScopedTypeId, scrypto_encode};

use radixd_index_store::{
    MINT_PLACE_UNKNOWN, Store, StoreError, Table, blueprint_type_key, decode_entity_vault,
    decode_nf_location, decode_nf_mint, decode_vault_balance, entity_vault_value, nf_data_key,
    nf_data_value, nf_entry_value, nf_location_value, nf_mint_order_key, nf_mint_value,
    nf_order_key, nf_order_value, substate_key, vault_balance_value, vault_history_key,
};
use radixd_indexer::seed_end;
use radixd_ingest::{
    burned_ids, minted_ids, nf_data_writes, storage_order_place, vault_creation_order,
    vault_id_changes,
};
use radixd_ledger_types::{LedgerHashes, RoundInfo, round_update};

use crate::node_db::NodeDb;

mod blueprints_seed;
mod codes_seed;
mod kv_seed;
mod lockers_seed;
use crate::rules::{
    DataEntry, ID_INDEX_PARTITION, KvEntry, NF_DATA_PARTITION, SeedError, SeedRow, VaultFact,
    ancestry_rows, balance_changed_in, balance_leaf, creation_leaf, details_substate,
    epoch_start_roots, global_entity, node_key, vault_fact,
};
pub use kv_seed::Dated;

/// Places given to ids that entered a vault in the same transaction when that receipt is
/// pruned: after any known place, in id order (their order among themselves is unknown).
const UNKNOWN_ID_PLACE: u32 = 0x8000_0000;

/// A non-fungible vault, its resource (read from its `TypeInfo`, which a node's substates give
/// before its ids) and the ids it holds: each id's SBOR and its key as stored.
type VaultIds = (NodeId, Option<NodeId>, Vec<(Vec<u8>, Vec<u8>)>);

/// Rows written per atomic seed write.
const CHUNK: usize = 50_000;
/// Bytes of keys and values held before they are written: ids' data can be kilobytes each.
const CHUNK_BYTES: usize = 32 << 20;

/// Rows a whole-table pass holds at once (vault balances, locations, creation places): the
/// pass's memory stays bounded however many rows mainnet has.
const PIECE: usize = 1_000_000;

/// A table's rows in key order, `PIECE` at a time.
struct Pieces<'a> {
    store: &'a Store,
    table: Table,
    from: Option<Vec<u8>>,
    size: usize,
}

impl Iterator for Pieces<'_> {
    type Item = Result<Vec<radixd_index_store::Row>, SeedFailure>;

    fn next(&mut self) -> Option<Self::Item> {
        let from = self.from.take()?;
        match self.store.rows_from(self.table, &from, self.size) {
            Err(e) => Some(Err(e.into())),
            Ok(rows) if rows.is_empty() => None,
            Ok(rows) => {
                if rows.len() == self.size {
                    // The smallest key after the piece's last.
                    self.from = rows.last().map(|(k, _)| [&k[..], &[0]].concat());
                }
                Some(Ok(rows))
            }
        }
    }
}

fn pieces(store: &Store, table: Table) -> Pieces<'_> {
    Pieces {
        store,
        table,
        from: Some(Vec::new()),
        size: PIECE,
    }
}

/// Why a seed stopped. Running it again redoes it from the start (its writes are absolute).
#[derive(Debug)]
pub enum SeedFailure {
    Node(rocksdb::Error),
    Store(StoreError),
    Rule(SeedError),
    /// The node's database is not laid out as expected (a family missing, a bad key).
    NodeLayout(String),
    /// The node's database holds no committed transaction.
    EmptyNode,
    /// No epoch ended in the last `searched` versions the node still holds.
    NoEpochStart {
        tip: u64,
        searched: u64,
    },
    /// No round update in the last `searched` versions the node still holds.
    NoRoundUpdate {
        tip: u64,
        searched: u64,
    },
    /// The view is not one ledger version: fungible vaults with a balance and fungible vaults
    /// with an owner do not match (a view without the node's write-ahead log, for one).
    Inconsistent {
        balances: u64,
        owned: u64,
    },
}

impl From<rocksdb::Error> for SeedFailure {
    fn from(e: rocksdb::Error) -> Self {
        Self::Node(e)
    }
}

impl From<StoreError> for SeedFailure {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

impl From<SeedError> for SeedFailure {
    fn from(e: SeedError) -> Self {
        Self::Rule(e)
    }
}

/// One step of a seed's verification: its name, time, and the process's resident memory and
/// its peak so far when the step ended (KiB; `None` where `/proc/self/status` cannot be read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyStep {
    pub name: &'static str,
    pub time: Duration,
    pub rss_kib: Option<u64>,
    pub peak_kib: Option<u64>,
}

/// The process's resident memory and its peak so far, in KiB, from `/proc/self/status`.
fn memory_kib() -> (Option<u64>, Option<u64>) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// Runs one verification step and notes it in the report.
fn verify_step(
    report: &mut SeedReport,
    name: &'static str,
    step: impl FnOnce(&mut SeedReport) -> Result<(), SeedFailure>,
) -> Result<(), SeedFailure> {
    let started = Instant::now();
    step(report)?;
    let (rss_kib, peak_kib) = memory_kib();
    report.verify_steps.push(VerifyStep {
        name,
        time: started.elapsed(),
        rss_kib,
        peak_kib,
    });
    Ok(())
}

/// What a seed did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedReport {
    /// The node's tip: the version the tables now stand at.
    pub tip: u64,
    /// The epoch start verification restarts from, and its roots.
    pub epoch_start: u64,
    pub epoch_start_roots: Option<LedgerHashes>,
    /// Substates read, and of them rows written (balances and vault resources).
    pub substates_read: u64,
    pub vault_balances: u64,
    pub vault_resources: u64,
    /// Parent rows and owner–resource–vault rows written, and records of vaults that no
    /// longer exist (skipped).
    pub parents: u64,
    pub entity_vaults: u64,
    pub gone_vaults: u64,
    pub substates_time: Duration,
    pub ancestry_time: Duration,
    /// Balance versions (the state tree's last write) checked against the receipt at that
    /// version: a real change, moved back to the last real change (the write left the value as
    /// it was), or left as is because no receipt or account index could tell.
    pub balance_versions_confirmed: u64,
    pub balance_versions_corrected: u64,
    pub balance_versions_unverifiable: u64,
    /// Of the corrected: those whose owner has no change index (not an account), found by
    /// reading receipts back from their rewrite; and the receipts so read.
    pub balance_versions_found_by_scan: u64,
    pub rewrite_scan_versions: u64,
    pub verify_time: Duration,
    /// Each step of the verification, in order, with what it took and the process's memory
    /// when it ended: to tell which step holds memory on a large ledger.
    pub verify_steps: Vec<VerifyStep>,
    /// Vaults whose place in their creating transaction came from its receipt, and those
    /// whose receipt is pruned (their place stays unknown).
    pub creation_order_known: u64,
    pub creation_order_unknown: u64,
    pub creation_order_time: Duration,
    /// The round the seeded index stands in.
    pub round: Option<RoundInfo>,
    /// Ids held in non-fungible vaults; of them, those that entered their vault in the same
    /// transaction as another (their order read from that receipt), and those whose receipt is
    /// pruned (their order among themselves unknown). An id's first-seen version is its leaf's:
    /// an id that left the vault and came back counts from its return.
    pub nf_ids: u64,
    pub nf_id_ties_ordered: u64,
    pub nf_id_ties_unknown: u64,
    /// Burned ids (their tombstones in the resources' data), each with its burn version read
    /// from its leaf; and held ids whose vault's resource was not read before them (no
    /// location written; 0 expected, as a node's `TypeInfo` sorts before its ids).
    pub nf_burned: u64,
    pub nf_ids_without_resource: u64,
    /// Location versions (the leaf's last write) checked as the balance versions are: the
    /// receipt deposits the id into its vault or burns it; moved back to the last receipt that
    /// did (found reading receipts back); or left as is (pruned receipts, or past the scan).
    pub location_versions_confirmed: u64,
    pub location_versions_corrected: u64,
    pub location_versions_unverifiable: u64,
    pub location_scan_versions: u64,
    /// Ids in the resources' data (each minted once; burned ones keep their tombstone), and
    /// their mint versions checked as the locations are: the receipt at the leaf's version
    /// creates the entry (its place among that receipt's mints read there); moved back to the
    /// receipt that did; or left at the leaf's, place unknown.
    pub nf_minted: u64,
    pub mint_versions_confirmed: u64,
    pub mint_versions_corrected: u64,
    pub mint_versions_unverifiable: u64,
    pub mint_scan_versions: u64,
    /// Data versions (each id's `nf_data` row, at its leaf's version: the same leaf as its
    /// `nf_mint` row) checked in the same passes: the receipt at the leaf writes the id's data;
    /// moved back to the last receipt that did (read back with the mints, which end at the
    /// mint, itself a data write); or left at the leaf's (pruned receipts, or past the scan).
    pub data_versions_confirmed: u64,
    pub data_versions_corrected: u64,
    pub data_versions_unverifiable: u64,
    /// Schemas nodes store, types named by blueprint interfaces, and non-fungible resources'
    /// data types, for reading ids' data as the Gateway does.
    pub schemas: u64,
    pub blueprint_types: u64,
    pub nf_data_types: u64,
    /// Key-value stores' entries (each at its leaf's version, first seen there, place
    /// unknown), the stores holding at least one value (a count row at the tip), and the
    /// stores' types.
    pub kv_entries: u64,
    pub kv_counts: u64,
    pub kv_types: u64,
    /// Entry versions (the leaf's last write) checked against the receipts: the receipt at the
    /// leaf's version writes the entry; moved back to the last receipt that did (read back);
    /// or left as is. Keys whose first sighting a receipt's creating write gave (with their
    /// place), and those left at their last write, place unknown.
    pub kv_versions_confirmed: u64,
    pub kv_versions_corrected: u64,
    pub kv_versions_unverifiable: u64,
    pub kv_first_seen_known: u64,
    pub kv_first_seen_unknown: u64,
    pub kv_scan_versions: u64,
    /// Global entities' metadata entries, read and dated as the key-value stores' entries are
    /// (the receipts read back are the same pass: `scan_versions` equals `kv_scan_versions`).
    pub metadata: Dated,
    /// Accounts' resource preferences and authorized depositors, read and dated as metadata
    /// is, by their last write: `first_seen_known` counts those whose place among that
    /// transaction's writes a receipt gave.
    pub resource_preferences: Dated,
    pub authorized_depositors: Dated,
    /// Account lockers: entries (an account's claims in a locker), the vaults read from their
    /// stores, and the touches dated (see `lockers_seed`).
    pub locker_entries: u64,
    pub locker_vaults: u64,
    pub locker_touches: u64,
    /// Packages' blueprint order (see `blueprints_seed`): touch rows written; (package,
    /// version) groups whose receipt named every blueprint dated there; blueprints dated at a
    /// version whose receipt does not name them; groups with no receipt.
    pub blueprint_touches: u64,
    pub blueprint_versions_confirmed: u64,
    pub blueprint_keys_unconfirmed: u64,
    pub blueprint_versions_unverifiable: u64,
    /// Packages' code order the same way (see `codes_seed`); and the original codes copied
    /// from the node's state (once per hash), their bytes, and VM types with no original code.
    pub code_touches: u64,
    pub code_versions_confirmed: u64,
    pub code_keys_unconfirmed: u64,
    pub code_versions_unverifiable: u64,
    pub codes_kept: u64,
    pub code_bytes: u64,
    pub codes_missing: u64,
    /// Global entities, each dated by its `TypeInfo`'s leaf (its creation).
    pub global_entities: u64,
    /// Substates entity details read (`substate`), each dated by its leaf.
    pub details_substates: u64,
    /// State-tree leaf lookups (balance versions, creation versions, ids), the tree nodes they
    /// read, and their time (inside the passes' times above).
    pub leaf_lookups: u64,
    pub tree_reads: u64,
    pub leaf_time: Duration,
}

/// Rows written `CHUNK` at a time, or sooner once they hold `CHUNK_BYTES`.
struct Chunked<'a> {
    store: &'a Store,
    rows: Vec<SeedRow>,
    bytes: usize,
}

impl<'a> Chunked<'a> {
    fn new(store: &'a Store) -> Self {
        Chunked {
            store,
            rows: Vec::with_capacity(CHUNK),
            bytes: 0,
        }
    }

    fn push(&mut self, row: SeedRow) -> Result<(), StoreError> {
        self.bytes += row.1.len() + row.2.len();
        self.rows.push(row);
        if self.rows.len() >= CHUNK || self.bytes >= CHUNK_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), StoreError> {
        if !self.rows.is_empty() {
            self.store.seed(&self.rows)?;
            self.rows.clear();
            self.bytes = 0;
        }
        Ok(())
    }
}

/// Receipts read back, at most, to find the real last change of vaults whose state-tree write is
/// a rewrite and whose owner keeps no change index.
pub const DEFAULT_REWRITE_SCAN: u64 = 20_000_000;

/// Receipts read back, at most, for the first sightings and last writes of key-value entries,
/// metadata and accounts' rules: all of them, down to the oldest the node keeps. The Gateway
/// lists those keys by first sighting, and only the receipts give it (measured on mainnet: with
/// 20 M, 1.37 M of 1.94 M key-value keys stayed undated and 19 of 22 stores listed in another
/// order; with all, none and 22/22, for 45 more minutes of seeding).
pub const DEFAULT_FIRST_SIGHTING_SCAN: u64 = u64::MAX;

/// Threads that decode receipts in the first-sighting scan at most when none are named: the
/// scan is bound by decoding, and eight already brought it from 40 to 8 minutes on mainnet.
pub const DEFAULT_SCAN_THREADS: usize = 8;

/// `threads`, or for 0 as many as the machine has, at most [`DEFAULT_SCAN_THREADS`].
fn scan_threads(threads: usize) -> usize {
    if threads > 0 {
        return threads;
    }
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(DEFAULT_SCAN_THREADS)
}

/// Seeds `store` (empty, or holding a seed cut short) from `node` at the node's tip, searching
/// at most `epoch_search` versions back for the epoch start to verify from, at most
/// [`DEFAULT_REWRITE_SCAN`] receipts back for rewritten balances and
/// [`DEFAULT_FIRST_SIGHTING_SCAN`] for first sightings.
///
/// # Errors
/// Any of [`SeedFailure`]; nothing moves the cursor until every row is in and consistent.
pub fn seed(node: &NodeDb, store: &Store, epoch_search: u64) -> Result<SeedReport, SeedFailure> {
    seed_with(node, store, epoch_search, DEFAULT_REWRITE_SCAN)
}

/// [`seed`], reading at most `rewrite_scan` receipts back for rewritten balances (0: none) and
/// [`DEFAULT_FIRST_SIGHTING_SCAN`] for first sightings.
///
/// # Errors
/// As [`seed`].
pub fn seed_with(
    node: &NodeDb,
    store: &Store,
    epoch_search: u64,
    rewrite_scan: u64,
) -> Result<SeedReport, SeedFailure> {
    seed_with_scans(
        node,
        store,
        epoch_search,
        rewrite_scan,
        DEFAULT_FIRST_SIGHTING_SCAN,
        0,
    )
}

/// [`seed_with`], reading at most `first_sighting` receipts back (instead of
/// `rewrite`) for the last writes and first sightings of key-value entries, metadata and
/// accounts' rules, decoding them in `threads` threads (0: [`DEFAULT_SCAN_THREADS`] at most,
/// as many as the machine has). On mainnet, reading and decoding every receipt (576 M) and
/// taking their writes out took 39 min 51 s in one thread and 7 min 50 s in eight (measured).
///
/// # Errors
/// As [`seed`].
pub fn seed_with_scans(
    node: &NodeDb,
    store: &Store,
    epoch_search: u64,
    rewrite: u64,
    first_sighting: u64,
    threads: usize,
) -> Result<SeedReport, SeedFailure> {
    let tip = node.tip()?.ok_or(SeedFailure::EmptyNode)?;
    let (epoch_start, roots) = find_epoch_start(node, tip, epoch_search)?;
    let mut report = SeedReport {
        tip,
        epoch_start,
        epoch_start_roots: Some(roots),
        ..SeedReport::default()
    };

    let started = Instant::now();
    let mut out = Chunked::new(store);
    // A vault's ids come in one run (a node's substates are together), gathered then written.
    let mut ids: Option<VaultIds> = None;
    let mut last_resource: Option<(NodeId, NodeId)> = None;
    let mut counting = kv_seed::Counting::default();
    node.for_each(node_db::SUBSTATES, |key, value| {
        report.substates_read += 1;
        entity_rows(node, tip, (key, value), &mut out, &mut report)?;
        let row = match vault_fact(key, value)? {
            None => return Ok(()),
            Some(VaultFact::Id { vault, id, sort }) => {
                if let Some(done) = gather_id(&mut ids, last_resource, vault, (id, sort)) {
                    write_vault_ids(node, tip, done, &mut out, &mut report)?;
                }
                return Ok(());
            }
            Some(VaultFact::Data(data)) => {
                return data_rows(node, tip, data, &mut out, &mut report);
            }
            Some(
                fact @ (VaultFact::Kv(_) | VaultFact::Metadata(_) | VaultFact::AccountRule { .. }),
            ) => return counting.entry((node, tip), fact, &mut out, &mut report),
            Some(
                fact @ (VaultFact::Schema { .. }
                | VaultFact::BlueprintTypes { .. }
                | VaultFact::DataType { .. }
                | VaultFact::IdType { .. }
                | VaultFact::KvType { .. }),
            ) => return type_rows(fact, &mut out, &mut report),
            Some(VaultFact::LockerClaim { claim, sort }) => {
                return lockers_seed::claim(node, tip, (&claim, sort), &mut out);
            }
            Some(VaultFact::Balance { vault, attos }) => {
                report.vault_balances += 1;
                let updated = node.upsert_version(tip, balance_leaf(&vault))?;
                (
                    Table::VaultBalance,
                    vault.as_bytes().to_vec(),
                    vault_balance_value(attos, updated),
                )
            }
            Some(VaultFact::Resource { vault, resource }) => {
                report.vault_resources += 1;
                last_resource = Some((vault, resource));
                (
                    Table::VaultResource,
                    vault.as_bytes().to_vec(),
                    resource.as_bytes().to_vec(),
                )
            }
        };
        out.push(row)?;
        Ok(())
    })?;
    if let Some(last) = ids.take() {
        write_vault_ids(node, tip, last, &mut out, &mut report)?;
    }
    counting.finish(tip, &mut out, &mut report)?;
    out.flush()?;
    report.substates_time = started.elapsed();

    // The resources are all in the tables now; the ancestry pass reads them back.
    let started = Instant::now();
    let mut lookup_error = None;
    node.for_each(node_db::ANCESTRY, |key, value| {
        let rows = ancestry_rows(
            key,
            value,
            |vault| {
                store
                    .lookup(Table::VaultResource, vault.as_bytes())
                    .map_err(|e| lookup_error = Some(e))
                    .ok()
                    .flatten()
                    .and_then(|r| r.try_into().ok().map(radix_common::prelude::NodeId))
            },
            |vault| node.upsert_version(tip, creation_leaf(vault)),
        );
        if let Some(e) = lookup_error.take() {
            return Err(e.into());
        }
        let rows = rows?;
        if rows.is_empty() {
            report.gone_vaults += 1;
        }
        for row in rows {
            match row.0 {
                Table::Parent => report.parents += 1,
                _ => report.entity_vaults += 1,
            }
            out.push(row)?;
        }
        Ok(())
    })?;
    out.flush()?;
    report.ancestry_time = started.elapsed();
    if report.vault_balances != report.entity_vaults {
        return Err(SeedFailure::Inconsistent {
            balances: report.vault_balances,
            owned: report.entity_vaults,
        });
    }

    check_and_derive(node, store, rewrite, first_sighting, threads, &mut report)?;

    let (round_version, round) = last_round(node, tip, epoch_search)?;
    report.round = Some(round);
    let end = seed_end(tip, epoch_start, &roots, (round_version, &round)).ok_or(
        SeedFailure::NoEpochStart {
            tip,
            searched: epoch_search,
        },
    )?;
    store.commit(&end)?;
    (report.leaf_lookups, report.tree_reads, report.leaf_time) = node.leaf_stats();
    Ok(report)
}

/// A global entity's row, when `key` is its `TypeInfo`: dated by that leaf (its creation).
fn global_row(
    node: &NodeDb,
    tip: u64,
    key: &[u8],
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    if let Some(entity) = global_entity(key)? {
        report.global_entities += 1;
        let created = node.upsert_version(tip, creation_leaf(&entity))?;
        out.push((
            Table::GlobalEntity,
            entity.as_bytes().to_vec(),
            created.to_be_bytes().to_vec(),
        ))?;
    }
    Ok(())
}

/// The rows of a global entity's substates: its creation, and the substates details read.
fn entity_rows(
    node: &NodeDb,
    tip: u64,
    substate: (&[u8], &[u8]),
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    global_row(node, tip, substate.0, out, report)?;
    details_row(node, tip, substate, out, report)
}

/// A substate entity details read, when `key` is one: as stored, at its leaf's version.
fn details_row(
    node: &NodeDb,
    tip: u64,
    (key, value): (&[u8], &[u8]),
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    if let Some((entity, partition, kept, sort)) = details_substate(key)? {
        report.details_substates += 1;
        let written = node.upsert_version(tip, (node_key(&entity), partition, sort))?;
        out.push((
            Table::Substate,
            substate_key(entity.as_bytes(), partition, &kept, written),
            value.to_vec(),
        ))?;
    }
    Ok(())
}

/// The passes over the written tables: versions checked against the receipts, then the rows
/// derived from them (mint order, history base, vault creation order).
fn check_and_derive(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    first_sighting_scan: u64,
    threads: usize,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let started = Instant::now();
    verify_step(report, "balance versions", |r| {
        verify_balance_versions(node, store, rewrite_scan, r)
    })?;
    verify_step(report, "location versions", |r| {
        verify_location_versions(node, store, rewrite_scan, r)
    })?;
    verify_step(report, "mint and data versions", |r| {
        verify_mint_versions(node, store, rewrite_scan, r)
    })?;
    verify_step(report, "key-value versions", |r| {
        kv_seed::verify_versions(node, store, first_sighting_scan, scan_threads(threads), r)
    })?;
    verify_step(report, "lockers", |r| lockers_seed::write_lockers(store, r))?;
    verify_step(report, "blueprint order", |r| {
        blueprints_seed::write_blueprint_touches(node, store, r)
    })?;
    verify_step(report, "code order", |r| {
        codes_seed::write_code_touches(node, store, r)
    })?;
    verify_step(report, "mint order", |_| write_mint_order(store))?;
    verify_step(report, "history base", |_| write_history_base(store))?;
    report.verify_time = started.elapsed();

    let started = Instant::now();
    fill_creation_order(node, store, report)?;
    report.creation_order_time = started.elapsed();
    Ok(())
}

/// An id's entry in its resource's data: its `nf_mint` row, at the leaf's version (the mint's,
/// unless the entry was written since: a data update, a burn; checked against the receipts
/// later), pushed here; and for a burned id its `nf_location` row, given back.
/// The rows of a schema, of a blueprint's named types, or of a resource's data type.
fn type_rows(
    fact: VaultFact,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let row = match fact {
        VaultFact::Schema { node, hash, schema } => {
            report.schemas += 1;
            (
                Table::Schema,
                [node.as_bytes(), &hash.0.0[..]].concat(),
                schema,
            )
        }
        VaultFact::BlueprintTypes {
            package,
            blueprint,
            types,
        } => {
            for (name, ScopedTypeId(hash, type_id)) in types {
                report.blueprint_types += 1;
                out.push((
                    Table::BlueprintType,
                    blueprint_type_key(package.as_bytes(), &blueprint, &name),
                    [&hash.0.0[..], &scrypto_encode(&type_id).unwrap_or_default()].concat(),
                ))?;
            }
            return Ok(());
        }
        VaultFact::DataType {
            resource,
            data_type,
        } => {
            report.nf_data_types += 1;
            (
                Table::NfDataType,
                resource.as_bytes().to_vec(),
                scrypto_encode(&data_type).unwrap_or_default(),
            )
        }
        VaultFact::IdType { resource, id_type } => (
            Table::NfIdType,
            resource.as_bytes().to_vec(),
            scrypto_encode(&id_type).unwrap_or_default(),
        ),
        VaultFact::KvType { store, types } => {
            report.kv_types += 1;
            (
                Table::KvType,
                store.as_bytes().to_vec(),
                scrypto_encode(&types).unwrap_or_default(),
            )
        }
        _ => return Ok(()),
    };
    out.push(row)?;
    Ok(())
}

fn data_rows(
    node: &NodeDb,
    tip: u64,
    DataEntry {
        resource,
        id,
        sort,
        burned,
        payload,
    }: DataEntry,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let leaf = node.upsert_version(tip, (node_key(&resource), NF_DATA_PARTITION, sort))?;
    let key = [resource.as_bytes(), &id[..]].concat();
    // The data as it stands, at its leaf's version until the mint check dates its last real
    // write; earlier values are not in the node's state.
    out.push((
        Table::NfData,
        nf_data_key(resource.as_bytes(), &id, leaf),
        nf_data_value(payload.as_deref()),
    ))?;
    report.nf_minted += 1;
    out.push((
        Table::NfMint,
        key.clone(),
        nf_mint_value(leaf, MINT_PLACE_UNKNOWN),
    ))?;
    if burned {
        report.nf_burned += 1;
        out.push((Table::NfLocation, key, nf_location_value(leaf, None)))?;
    }
    Ok(())
}

/// Writes one vault's ids, each first seen at its leaf's version; ids sharing a version are
/// ordered as that receipt lists them entering the vault.
/// Adds an id to the vault being gathered; when it is another vault's, starts that vault and
/// gives back the finished one.
fn gather_id(
    ids: &mut Option<VaultIds>,
    last_resource: Option<(NodeId, NodeId)>,
    vault: NodeId,
    id: (Vec<u8>, Vec<u8>),
) -> Option<VaultIds> {
    match ids {
        Some((current, _, held)) if *current == vault => {
            held.push(id);
            None
        }
        _ => {
            let resource = last_resource.and_then(|(v, r)| (v == vault).then_some(r));
            ids.replace((vault, resource, vec![id]))
        }
    }
}

fn write_vault_ids(
    node: &NodeDb,
    tip: u64,
    (vault, resource, held): VaultIds,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let key = node_key(&vault);
    let mut by_version: BTreeMap<u64, Vec<Vec<u8>>> = BTreeMap::new();
    for (id, sort) in held {
        let version = node.upsert_version(tip, (key.clone(), ID_INDEX_PARTITION, sort))?;
        by_version.entry(version).or_default().push(id);
    }
    for (version, mut group) in by_version {
        let placed: Vec<(Vec<u8>, u32)> = if group.len() == 1 {
            group.into_iter().map(|id| (id, 0)).collect()
        } else {
            match id_order(node, version, &vault)? {
                Some(order) if group.iter().all(|id| order.contains_key(id)) => {
                    report.nf_id_ties_ordered += group.len() as u64;
                    group
                        .into_iter()
                        .map(|id| {
                            let place = order.get(&id).copied().unwrap_or(UNKNOWN_ID_PLACE);
                            (id, place)
                        })
                        .collect()
                }
                _ => {
                    report.nf_id_ties_unknown += group.len() as u64;
                    group.sort();
                    (UNKNOWN_ID_PLACE..)
                        .zip(group)
                        .map(|(p, id)| (id, p))
                        .collect()
                }
            }
        };
        for (id, place) in placed {
            report.nf_ids += 1;
            out.push((
                Table::NfEntry,
                [vault.as_bytes(), &id[..]].concat(),
                nf_entry_value(version, place, true),
            ))?;
            out.push((
                Table::NfOrder,
                nf_order_key(vault.as_bytes(), version, place),
                nf_order_value(true, &id),
            ))?;
            match resource {
                Some(resource) => out.push((
                    Table::NfLocation,
                    [resource.as_bytes(), &id[..]].concat(),
                    nf_location_value(version, Some(vault.as_bytes())),
                ))?,
                None => report.nf_ids_without_resource += 1,
            }
        }
    }
    Ok(())
}

/// The ids entering `vault` at `version`, each with its place in the receipt's order; `None`
/// when the receipt is pruned.
fn id_order(
    node: &NodeDb,
    version: u64,
    vault: &NodeId,
) -> Result<Option<std::collections::HashMap<Vec<u8>, u32>>, SeedFailure> {
    let Some(receipt) = decoded_receipt(node, version)? else {
        return Ok(None);
    };
    let changes = vault_id_changes(&receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    Ok(Some(
        (0u32..)
            .zip(changes.into_iter().filter(|c| c.deposited))
            .filter(|(_, c)| c.vault == *vault)
            .map(|(place, c)| (c.key, place))
            .collect(),
    ))
}

/// The last round update at or before `tip`, searching back at most `search` versions (an
/// epoch start is a round update too, so the epoch search bounds this one).
fn last_round(node: &NodeDb, tip: u64, search: u64) -> Result<(u64, RoundInfo), SeedFailure> {
    let lowest = tip.saturating_sub(search).max(1);
    let mut version = tip;
    while version >= lowest {
        let Some(raw) = node.raw_transaction(version)? else {
            break;
        };
        if let Some(round) = round_update(&raw) {
            return Ok((version, round));
        }
        version -= 1;
    }
    Err(SeedFailure::NoRoundUpdate {
        tip,
        searched: tip - version,
    })
}

fn find_epoch_start(
    node: &NodeDb,
    tip: u64,
    epoch_search: u64,
) -> Result<(u64, LedgerHashes), SeedFailure> {
    let lowest = tip.saturating_sub(epoch_search).max(1);
    let mut version = tip;
    while version >= lowest {
        let Some((receipt, identifiers)) = node.receipt_and_identifiers(version)? else {
            break;
        };
        if let Some(roots) = epoch_start_roots(&receipt, &identifiers)? {
            return Ok((version, roots));
        }
        version -= 1;
    }
    Err(SeedFailure::NoEpochStart {
        tip,
        searched: tip - version,
    })
}

/// The global root of a node, walking the seeded `parent` rows.
fn global_root(store: &Store, node: &NodeId) -> Result<Option<NodeId>, SeedFailure> {
    let mut current = *node;
    for _ in 0..64 {
        if current.is_global() {
            return Ok(Some(current));
        }
        let Some(row) = store.lookup(Table::Parent, current.as_bytes())? else {
            return Ok(None);
        };
        let Some(parent) = row.get(..NodeId::LENGTH).and_then(|b| b.try_into().ok()) else {
            return Ok(None);
        };
        current = NodeId(parent);
    }
    Ok(None)
}

fn is_account(node: &NodeId) -> bool {
    matches!(
        node.entity_type(),
        Some(
            EntityType::GlobalAccount
                | EntityType::GlobalPreallocatedSecp256k1Account
                | EntityType::GlobalPreallocatedEd25519Account
        )
    )
}

pub(crate) fn decoded_receipt(
    node: &NodeDb,
    version: u64,
) -> Result<Option<radixd_ledger_types::LedgerTransactionReceipt>, SeedFailure> {
    let Some((receipt, _)) = node.receipt_and_identifiers(version)? else {
        return Ok(None);
    };
    radixd_ledger_types::decode_receipt(&receipt)
        .map(Some)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))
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
    let mut found = None;
    let mut gap = false;
    node.account_changes_before(owner.as_bytes(), before, |version| {
        match decoded_receipt(node, version)? {
            None => {
                gap = true;
                Ok(true)
            }
            Some(receipt) if balance_changed_in(&receipt, vault) => {
                found = Some(version);
                Ok(true)
            }
            Some(_) => Ok(false),
        }
    })?;
    Ok(if gap { None } else { found })
}

/// Checks every seeded balance version against the receipt at that version (each receipt read
/// once), and moves the ones that are only a rewrite back to the last real change.
fn verify_balance_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut unindexed = HashMap::new();
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::VaultBalance) {
        let piece = piece?;
        let mut by_version: BTreeMap<u64, Vec<(NodeId, [u8; 24])>> = BTreeMap::new();
        for (vault, value) in piece {
            let vault = NodeId(vault.as_slice().try_into().map_err(|_| {
                SeedFailure::NodeLayout("a vault_balance key is not a node id".into())
            })?);
            let (attos, version) = decode_vault_balance(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed vault_balance value".into()))?;
            by_version.entry(version).or_default().push((vault, attos));
        }
        for (version, vaults) in by_version {
            let Some(receipt) = decoded_receipt(node, version)? else {
                report.balance_versions_unverifiable += vaults.len() as u64;
                continue;
            };
            for (vault, attos) in vaults {
                if balance_changed_in(&receipt, &vault) {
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
                        unindexed.insert(vault, (version, attos));
                    }
                }
            }
        }
    }
    let (found, read) = scan_for_changes(node, &mut unindexed, rewrite_scan)?;
    report.rewrite_scan_versions = read;
    report.balance_versions_found_by_scan = found.len() as u64;
    report.balance_versions_corrected += found.len() as u64;
    report.balance_versions_unverifiable += unindexed.len() as u64;
    for (vault, (real, attos)) in found {
        out.push((
            Table::VaultBalance,
            vault.as_bytes().to_vec(),
            vault_balance_value(attos, real),
        ))?;
    }
    out.flush()?;
    Ok(())
}

/// A location row being checked: its key and the vault it names (`None`: burned).
type Location = (Vec<u8>, Option<[u8; 30]>);

/// What a receipt does to ids' locations, one key per event: `D` ‖ vault ‖ id for an id
/// deposited into a vault, `B` ‖ resource ‖ id for a burn.
fn location_events(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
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

/// Checks every seeded location version against the receipt at that version, and moves the
/// ones that are only a rewrite of the leaf back to the last receipt that put the id there.
fn verify_location_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut pending: HashMap<Vec<u8>, (u64, Location)> = HashMap::new();
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::NfLocation) {
        let piece = piece?;
        let mut by_version: BTreeMap<u64, Vec<(Vec<u8>, Location)>> = BTreeMap::new();
        for (key, value) in piece {
            let (version, vault) = decode_nf_location(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed nf_location value".into()))?;
            let (resource, id) = key.split_at_checked(NodeId::LENGTH).ok_or_else(|| {
                SeedFailure::NodeLayout("an nf_location key shorter than a node id".into())
            })?;
            let event = match vault {
                Some(vault) => [b"D", &vault[..], id].concat(),
                None => [b"B", resource, id].concat(),
            };
            by_version
                .entry(version)
                .or_default()
                .push((event, (key.clone(), vault)));
        }
        for (version, rows) in by_version {
            let Some(receipt) = decoded_receipt(node, version)? else {
                report.location_versions_unverifiable += rows.len() as u64;
                continue;
            };
            let events = location_events(&receipt, version)?;
            for (event, location) in rows {
                if events.contains(&event) {
                    report.location_versions_confirmed += 1;
                } else {
                    pending.insert(event, (version, location));
                }
            }
        }
    }
    let top = pending.values().map(|(v, _)| *v).max();
    let mut read = 0u64;
    if let Some(top) = top.filter(|_| rewrite_scan > 0) {
        node.receipts_back(top, |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            read += 1;
            for event in location_events(&receipt, version)? {
                let found = pending
                    .get(&event)
                    .is_some_and(|(rewrite, _)| *rewrite > version);
                if let Some((_, (key, vault))) = found.then(|| pending.remove(&event)).flatten() {
                    report.location_versions_corrected += 1;
                    let vault = vault.as_ref().map(|v| &v[..]);
                    out.push((Table::NfLocation, key, nf_location_value(version, vault)))?;
                }
            }
            Ok(pending.is_empty() || read >= rewrite_scan)
        })?;
    }
    report.location_scan_versions = read;
    report.location_versions_unverifiable += pending.len() as u64;
    out.flush()?;
    Ok(())
}

/// What a receipt mints: each id's `nf_mint` key (resource ‖ id) and its place among the
/// receipt's mints.
fn mint_events(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    version: u64,
) -> Result<HashMap<Vec<u8>, u32>, SeedFailure> {
    let minted = minted_ids(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    Ok((0u32..)
        .zip(minted)
        .map(|(place, (resource, id))| ([resource.as_bytes(), &id[..]].concat(), place))
        .collect())
}

/// What a receipt writes to ids' data: each id's `nf_mint` key (resource ‖ id).
fn data_events(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    version: u64,
) -> Result<HashSet<Vec<u8>>, SeedFailure> {
    let written = nf_data_writes(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    Ok(written
        .into_iter()
        .map(|(resource, id, _)| [resource.as_bytes(), &id[..]].concat())
        .collect())
}

/// Checks every seeded mint version (its leaf's) against the receipt at that version, taking
/// the id's place among that receipt's mints; the ones whose leaf was written since are read
/// back to the receipt that minted them. Each id's data version (the same leaf) is checked in
/// the same reads: kept where that receipt writes the data, else moved back to the last
/// receipt that did, found reading back before the mint (a mint writes the data).
fn verify_mint_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut pending: HashMap<Vec<u8>, u64> = HashMap::new();
    let mut data_pending: HashMap<Vec<u8>, u64> = HashMap::new();
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::NfMint) {
        let mut by_version: BTreeMap<u64, Vec<Vec<u8>>> = BTreeMap::new();
        for (key, value) in piece? {
            let (version, _) = decode_nf_mint(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed nf_mint value".into()))?;
            by_version.entry(version).or_default().push(key);
        }
        for (version, keys) in by_version {
            let Some(receipt) = decoded_receipt(node, version)? else {
                report.mint_versions_unverifiable += keys.len() as u64;
                report.data_versions_unverifiable += keys.len() as u64;
                continue;
            };
            let events = mint_events(&receipt, version)?;
            let data = data_events(&receipt, version)?;
            for key in keys {
                if data.contains(&key) {
                    report.data_versions_confirmed += 1;
                } else {
                    data_pending.insert(key.clone(), version);
                }
                match events.get(&key) {
                    Some(place) => {
                        report.mint_versions_confirmed += 1;
                        out.push((Table::NfMint, key, nf_mint_value(version, *place)))?;
                    }
                    None => {
                        pending.insert(key, version);
                    }
                }
            }
        }
    }
    let top = pending.values().chain(data_pending.values()).max().copied();
    let mut read = 0u64;
    let mut moves = Vec::new();
    if let Some(top) = top.filter(|_| rewrite_scan > 0) {
        node.receipts_back(top, |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            read += 1;
            for (key, place) in mint_events(&receipt, version)? {
                if pending.get(&key).is_some_and(|leaf| *leaf > version) {
                    pending.remove(&key);
                    report.mint_versions_corrected += 1;
                    out.push((Table::NfMint, key, nf_mint_value(version, place)))?;
                }
            }
            if !data_pending.is_empty() {
                for key in data_events(&receipt, version)? {
                    if let Some(leaf) = data_pending.remove(&key) {
                        if leaf > version {
                            report.data_versions_corrected += 1;
                            moves.push(data_move(&key, leaf, version));
                        } else {
                            data_pending.insert(key, leaf);
                        }
                    }
                }
            }
            Ok((pending.is_empty() && data_pending.is_empty()) || read >= rewrite_scan)
        })?;
    }
    report.mint_scan_versions = read;
    report.mint_versions_unverifiable += pending.len() as u64;
    report.data_versions_unverifiable += data_pending.len() as u64;
    out.flush()?;
    for chunk in moves.chunks(1_000) {
        store.seed_moves(chunk)?;
    }
    Ok(())
}

/// The move of an id's data row (`nf_mint` key `key`) from its leaf's version to its last real
/// write.
fn data_move(key: &[u8], leaf: u64, real: u64) -> (Table, Vec<u8>, Vec<u8>) {
    let at = |v: u64| [key, &v.to_be_bytes()[..]].concat();
    (Table::NfData, at(leaf), at(real))
}

/// Each resource's ids in mint order, with its running count of minted ids, from the checked
/// `nf_mint` rows (a resource's rows are together, keyed by it).
fn write_mint_order(store: &Store) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let mut current: Option<[u8; 30]> = None;
    let mut mints: Vec<(u64, u32, Vec<u8>)> = Vec::new();
    for piece in pieces(store, Table::NfMint) {
        for (key, value) in piece? {
            let (version, place) = decode_nf_mint(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed nf_mint value".into()))?;
            let (resource, id) = key
                .split_first_chunk::<30>()
                .ok_or_else(|| SeedFailure::NodeLayout("an nf_mint key too short".into()))?;
            if current.as_ref() != Some(resource)
                && let Some(done) = current.replace(*resource)
            {
                push_mint_order(&done, &mut mints, &mut out)?;
            }
            mints.push((version, place, id.to_vec()));
        }
    }
    if let Some(done) = current {
        push_mint_order(&done, &mut mints, &mut out)?;
    }
    out.flush()?;
    Ok(())
}

/// One resource's mints, sorted into mint order, as `nf_mint_order` rows with the count of ids
/// minted so far.
fn push_mint_order(
    resource: &[u8; 30],
    mints: &mut Vec<(u64, u32, Vec<u8>)>,
    out: &mut Chunked<'_>,
) -> Result<(), SeedFailure> {
    // Ids minted together whose places are unknown sort as the node stores them (see
    // `storage_order_place`).
    mints.sort_by_cached_key(|(version, place, id)| {
        (
            *version,
            storage_order_place(*place, MINT_PLACE_UNKNOWN, id),
            id.clone(),
        )
    });
    for (count, (version, place, id)) in (1u64..).zip(mints.drain(..)) {
        out.push((
            Table::NfMintOrder,
            nf_mint_order_key(
                resource,
                version,
                storage_order_place(place, MINT_PLACE_UNKNOWN, &id),
                &id,
            ),
            count.to_be_bytes().to_vec(),
        ))?;
    }
    Ok(())
}

/// A vault's balance in attos with a version: its rewrite while pending, its real last change
/// once found.
type VersionedBalance = (u64, [u8; 24]);

/// Each vault's balance as the first row of its history, at its (checked) last write: reads at
/// an earlier version can then go back as far as that.
fn write_history_base(store: &Store) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::VaultBalance) {
        for (vault, value) in piece? {
            let (attos, version) = decode_vault_balance(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed vault_balance value".into()))?;
            out.push((
                Table::VaultHistory,
                vault_history_key(&vault, version),
                attos.to_vec(),
            ))?;
        }
    }
    out.flush()?;
    Ok(())
}

/// Reads receipts back from the newest rewrite, at most `budget` of them and never past a
/// pruned one, for each vault's last real balance change below its rewrite. Found vaults
/// leave `pending` with their real version; the rest stay. Returns the found and the count of
/// receipts read.
fn scan_for_changes(
    node: &NodeDb,
    pending: &mut HashMap<NodeId, VersionedBalance>,
    budget: u64,
) -> Result<(Vec<(NodeId, VersionedBalance)>, u64), SeedFailure> {
    let mut found = Vec::new();
    let Some(top) = pending.values().map(|(rewrite, _)| *rewrite).max() else {
        return Ok((found, 0));
    };
    let mut read = 0;
    if budget == 0 {
        return Ok((found, 0));
    }
    node.receipts_back(top, |version, bytes| {
        let receipt = radixd_ledger_types::decode_receipt(bytes)
            .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
        read += 1;
        for vault in receipt
            .state_changes
            .substate_level_changes
            .by_node_id
            .keys()
        {
            let Some(&(rewrite, attos)) = pending.get(vault) else {
                continue;
            };
            if rewrite > version && balance_changed_in(&receipt, vault) {
                pending.remove(vault);
                found.push((*vault, (version, attos)));
            }
        }
        Ok(pending.is_empty() || read >= budget)
    })?;
    Ok((found, read))
}

/// Fills in each vault's place among the vaults its creating transaction created, from that
/// receipt (each read once); where the receipt is pruned the place stays unknown.
fn fill_creation_order(
    node: &NodeDb,
    store: &Store,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::EntityVault) {
        let piece = piece?;
        let mut by_version: BTreeMap<u64, Vec<(Vec<u8>, NodeId)>> = BTreeMap::new();
        for (key, value) in piece {
            let (created, _) = decode_entity_vault(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed entity_vault value".into()))?;
            let vault = key
                .get(2 * NodeId::LENGTH..)
                .and_then(|b| b.try_into().ok())
                .map(NodeId)
                .ok_or_else(|| {
                    SeedFailure::NodeLayout("an entity_vault key is not 3 node ids".into())
                })?;
            by_version.entry(created).or_default().push((key, vault));
        }
        for (version, rows) in by_version {
            let Some(receipt) = decoded_receipt(node, version)? else {
                report.creation_order_unknown += rows.len() as u64;
                continue;
            };
            let order = vault_creation_order(&receipt)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            for (key, vault) in rows {
                // The state tree says the vault was created here, so the receipt must create it.
                let place = order.get(&vault).copied().ok_or_else(|| {
                    SeedFailure::Rule(SeedError::Receipt(format!(
                        "{version} does not create {vault:?}, though the state tree says so"
                    )))
                })?;
                report.creation_order_known += 1;
                out.push((Table::EntityVault, key, entity_vault_value(version, place)))?;
            }
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod piece_tests {
    #![allow(clippy::unwrap_used, reason = "test")]

    use radixd_index_store::{Batch, Store, Table};

    #[test]
    fn each_resource_s_mints_are_counted_from_one_in_mint_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let (a, b) = ([1u8; 30], [2u8; 30]);
        // nf_mint rows: resource ‖ id → (version, place); keyed by id, not by mint order.
        let rows = [
            (a, b"x", 5, 0),
            (a, b"y", 3, 1),
            (b, b"x", 4, 0),
            (b, b"z", 4, 1),
        ];
        store
            .seed(
                &rows
                    .iter()
                    .map(|(r, id, v, p)| {
                        (
                            Table::NfMint,
                            [&r[..], &id[..]].concat(),
                            radixd_index_store::nf_mint_value(*v, *p),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        super::write_mint_order(&store).unwrap();
        let order: Vec<(Vec<u8>, u64)> = store
            .scan_prefix(Table::NfMintOrder, &[])
            .unwrap()
            .into_iter()
            .map(|(k, v)| (k, u64::from_be_bytes(v.try_into().unwrap())))
            .collect();
        let key = radixd_index_store::nf_mint_order_key;
        assert_eq!(
            order,
            [
                (key(&a, 3, 1, b"y"), 1),
                (key(&a, 5, 0, b"x"), 2),
                (key(&b, 4, 0, b"x"), 1),
                (key(&b, 4, 1, b"z"), 2),
            ]
        );
    }

    #[test]
    fn a_table_read_in_pieces_gives_every_row_once_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        // Keys where one is a prefix of the next: the piece boundary must not skip `ab`.
        let keys: Vec<Vec<u8>> = vec![
            b"a".to_vec(),
            b"ab".to_vec(),
            b"b".to_vec(),
            b"b\0".to_vec(),
            b"c".to_vec(),
        ];
        let mut batch = Batch::new(1, 1);
        for k in &keys {
            batch.put(Table::Parent, k.clone(), vec![1]);
        }
        store.commit(&batch).unwrap();
        for size in [1, 2, 3, 5, 6] {
            let pieces = super::Pieces {
                store: &store,
                table: Table::Parent,
                from: Some(Vec::new()),
                size,
            };
            let read: Vec<Vec<u8>> = pieces.flat_map(|p| p.unwrap()).map(|(k, _)| k).collect();
            assert_eq!(read, keys, "pieces of {size}");
        }
    }
}
