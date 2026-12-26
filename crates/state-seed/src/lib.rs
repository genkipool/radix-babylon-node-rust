//! Seeds the indexer's tables from the state a node already holds, so a new indexer starts
//! "healthy" at the node's tip instead of replaying the ledger from genesis (owner decision
//! 2026-12-08; the history before the seed comes from the Parquet export, F4).
//!
//! [`rules`] turns the node's rows into the indexer's rows without I/O; [`node_db`] reads the
//! node's RocksDB as a read-only secondary instance (the node keeps running); [`seed`] drives
//! both into a [`Store`].
#![warn(missing_docs)]

pub mod node_db;
pub mod rules;

mod blueprints_seed;
mod chunked;
mod codes_seed;
mod history;
mod holders_seed;
mod kv_seed;
mod lockers_seed;
mod markers_seed;
mod mints;
mod pending;
mod report;
mod rows;
mod schemas_seed;
mod subintents_seed;
mod tip;
mod totals_seed;
mod uptime_seed;
mod verify_versions;

pub use holders_seed::seed_holders;
pub use kv_seed::Dated;
pub use markers_seed::{MarkerSeed, seed_markers};
pub use pending::DEFAULT_PENDING_BUDGET;
pub use report::{SeedFailure, SeedReport, VerifyStep};
pub use totals_seed::{TotalsSeed, seed_totals};

use std::time::Instant;

use radix_common::prelude::NodeId;
use radixd_index_store::{Rows, Store, Table, vault_balance_value};
use radixd_indexer::{DEFAULT_ROUND_WINDOW, seed_end};

use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rows::{
    check_and_derive, data_rows, entity_rows, gather_id, type_rows, write_vault_ids,
};
use crate::rules::{SeedError, VaultFact, ancestry_rows, balance_leaf, creation_leaf, vault_fact};
use crate::tip::{find_epoch_start, last_round};

/// Places given to ids that entered a vault in the same transaction when that receipt is
/// pruned: after any known place, in id order (their order among themselves is unknown).
const UNKNOWN_ID_PLACE: u32 = 0x8000_0000;

/// A non-fungible vault, its resource (read from its `TypeInfo`, which a node's substates give
/// before its ids) and the ids it holds: each id's SBOR and its key as stored.
type VaultIds = (NodeId, Option<NodeId>, Vec<(Vec<u8>, Vec<u8>)>);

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

/// Seeds `store` from `node` at the node's tip, searching at most `epoch_search` versions back
/// for the epoch start to verify from, at most [`DEFAULT_REWRITE_SCAN`] receipts back for
/// rewritten balances and [`DEFAULT_FIRST_SIGHTING_SCAN`] for first sightings.
///
/// `store` must be empty (as for every `seed_*` entry): rows a seed cut short left describe its
/// own tip, and state gone since would stay. [`Store::clear_unfollowed`] empties such a store;
/// `radixd` runs it before it starts `radixd index-seed`.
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
    let limits = SeedLimits {
        rewrite,
        first_sighting,
        threads,
        ..SeedLimits::default()
    };
    seed_with_limits(node, store, epoch_search, limits)
}

/// How far a seed reads receipts back, in how many threads, and how much memory the entries
/// waiting for them may take before they go to disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedLimits {
    /// Receipts read back for rewritten balances, locations, mints and data (0: none).
    pub rewrite: u64,
    /// Receipts read back for first sightings and last writes of key-value entries, metadata
    /// and accounts' rules.
    pub first_sighting: u64,
    /// Threads decoding receipts in the first-sighting scan (0: as many as the machine has, at
    /// most [`DEFAULT_SCAN_THREADS`]).
    pub threads: usize,
    /// Estimated bytes of pending entries each check step holds in memory (see
    /// [`DEFAULT_PENDING_BUDGET`]); the rest wait on disk.
    pub pending_budget: usize,
    /// Versions behind the tip whose transactions get their `tx_marker` rows (`None`: all the
    /// node keeps). As many as the follower keeps: it prunes the rest.
    pub markers: Option<u64>,
}

impl Default for SeedLimits {
    fn default() -> Self {
        Self {
            rewrite: DEFAULT_REWRITE_SCAN,
            first_sighting: DEFAULT_FIRST_SIGHTING_SCAN,
            threads: 0,
            pending_budget: DEFAULT_PENDING_BUDGET,
            markers: Some(DEFAULT_ROUND_WINDOW),
        }
    }
}

/// [`seed`] within `limits`.
///
/// # Errors
/// As [`seed`].
pub fn seed_with_limits(
    node: &NodeDb,
    store: &Store,
    epoch_search: u64,
    limits: SeedLimits,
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
    let mut schemas = schemas_seed::Schemas::default();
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
            Some(VaultFact::Schema(schema)) => {
                return schemas.entry((node, tip), schema, &mut out, &mut report);
            }
            Some(VaultFact::Map(fact)) => {
                return counting.entry((node, tip), fact, &mut out, &mut report);
            }
            Some(
                fact @ (VaultFact::BlueprintTypes { .. }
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
    schemas.finish(node, &mut out, &mut report)?;
    out.flush()?;
    report.substates_time = started.elapsed();

    ancestry_pass(node, store, &mut out, &mut report)?;
    if report.vault_balances != report.entity_vaults {
        return Err(SeedFailure::Inconsistent {
            balances: report.vault_balances,
            owned: report.entity_vaults,
        });
    }

    check_and_derive(node, store, limits, &mut report)?;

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

/// The ancestry records' rows: each entity's parent and the vaults it owns. The vaults' resources
/// are in the tables by now, and read back from them.
fn ancestry_pass(
    node: &NodeDb,
    store: &Store,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let tip = report.tip;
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
    Ok(())
}

pub(crate) fn decoded_receipt(
    node: &NodeDb,
    version: u64,
) -> Result<Option<radixd_ledger_types::LedgerTransactionReceipt>, SeedFailure> {
    let Some((receipt, _)) = node.receipt_and_identifiers(version)? else {
        return Ok(None);
    };
    Ok(Some(decode_stored(version, &receipt)?))
}

/// The receipt the node stores for `version`, decoded.
pub(crate) fn decode_stored(
    version: u64,
    receipt: &[u8],
) -> Result<radixd_ledger_types::LedgerTransactionReceipt, SeedError> {
    radixd_ledger_types::decode_receipt(receipt)
        .map_err(|e| SeedError::Receipt(format!("{version}: {e:?}")))
}

#[cfg(test)]
mod piece_tests;
