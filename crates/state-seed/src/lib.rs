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

mod badges_seed;
mod blueprints_seed;
mod chunked;
mod codes_seed;
mod history;
mod holders_seed;
mod kv_seed;
mod lockers_seed;
mod markers_seed;
mod mints;
mod oldest;
mod pending;
mod receipt_pass;
mod report;
mod rows;
mod schemas_seed;
mod subintents_seed;
mod supply_seed;
mod tip;
mod totals_seed;
mod uptime_seed;
mod vault_ids_seed;
mod verify_versions;
mod wanted;

pub use holders_seed::seed_holders;
pub use kv_seed::Dated;
pub use markers_seed::{MarkerSeed, seed_markers};
pub use pending::DEFAULT_PENDING_BUDGET;
pub use report::{SeedFailure, SeedReport, VerifyStep};
pub use supply_seed::{Burned, supply_from_state};
pub use tip::ready;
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

/// Places given to a vault's ids until a receipt tells theirs: after any known place, in id order
/// (their order among themselves is unknown).
const UNKNOWN_ID_PLACE: u32 = 0x8000_0000;

/// A non-fungible vault, its resource (read from its `TypeInfo`, which a node's substates give
/// before its ids) and the ids it holds: each id's SBOR and its key as stored.
type VaultIds = (NodeId, Option<NodeId>, Vec<(Vec<u8>, Vec<u8>)>);

/// Threads that decode the receipts at most when none are named: the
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
/// for the epoch start to verify from, within [`SeedLimits::default`]. Every receipt the node
/// keeps is read: only they date a row whose leaf was rewritten, and order a store's keys as the
/// Gateway does, by first sighting.
///
/// `store` must be empty (as for every `seed_*` entry): rows a seed cut short left describe its
/// own tip, and state gone since would stay. [`Store::clear_unfollowed`] empties such a store;
/// `radixd` runs it before it starts `radixd index-seed`.
///
/// # Errors
/// Any of [`SeedFailure`]; nothing moves the cursor until every row is in and consistent.
pub fn seed(node: &NodeDb, store: &Store, epoch_search: u64) -> Result<SeedReport, SeedFailure> {
    seed_with_limits(node, store, epoch_search, SeedLimits::default())
}

/// In how many threads a seed reads the receipts, how much memory the entries waiting for them
/// may take before they go to disk, and how many transactions it marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedLimits {
    /// Threads decoding the receipts (0: as many as the machine has, at
    /// most [`DEFAULT_SCAN_THREADS`]).
    pub threads: usize,
    /// Estimated bytes of pending entries the checks hold in memory together (see
    /// [`DEFAULT_PENDING_BUDGET`]); the rest wait on disk.
    pub pending_budget: usize,
    /// Versions behind the tip whose transactions get their `tx_marker` rows (`None`: all the
    /// node keeps). As many as the follower keeps: it prunes the rest.
    pub markers: Option<u64>,
}

impl Default for SeedLimits {
    fn default() -> Self {
        Self {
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
                    write_vault_ids((node, tip), done, &mut out, &mut report)?;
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
        write_vault_ids((node, tip), last, &mut out, &mut report)?;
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
