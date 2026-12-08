//! Seeds the indexer's tables from the state a node already holds, so a new indexer starts
//! "healthy" at the node's tip instead of replaying the ledger from genesis (owner decision
//! 2026-12-08; the history before the seed comes from the Parquet export, F4).
//!
//! [`rules`] turns the node's rows into the indexer's rows without I/O; [`node_db`] reads the
//! node's RocksDB as a read-only secondary instance (the node keeps running); [`seed`] drives
//! both into a [`Store`].

pub mod node_db;
pub mod rules;

use std::time::{Duration, Instant};

use radixd_index_store::{Store, StoreError, Table, vault_balance_value};
use radixd_indexer::seed_end;
use radixd_ledger_types::LedgerHashes;

use crate::node_db::NodeDb;
use crate::rules::{
    SeedError, SeedRow, VaultFact, ancestry_rows, balance_leaf, creation_leaf, epoch_start_roots,
    vault_fact,
};

/// Rows written per atomic seed write.
const CHUNK: usize = 50_000;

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
}

struct Chunked<'a> {
    store: &'a Store,
    rows: Vec<SeedRow>,
}

impl Chunked<'_> {
    fn push(&mut self, row: SeedRow) -> Result<(), StoreError> {
        self.rows.push(row);
        if self.rows.len() >= CHUNK {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), StoreError> {
        if !self.rows.is_empty() {
            self.store.seed(&self.rows)?;
            self.rows.clear();
        }
        Ok(())
    }
}

/// Seeds `store` (empty, or holding a seed cut short) from `node` at the node's tip, searching
/// at most `epoch_search` versions back for the epoch start to verify from.
///
/// # Errors
/// Any of [`SeedFailure`]; nothing moves the cursor until every row is in and consistent.
pub fn seed(node: &NodeDb, store: &Store, epoch_search: u64) -> Result<SeedReport, SeedFailure> {
    let tip = node.tip()?.ok_or(SeedFailure::EmptyNode)?;
    let (epoch_start, roots) = find_epoch_start(node, tip, epoch_search)?;
    let mut report = SeedReport {
        tip,
        epoch_start,
        epoch_start_roots: Some(roots),
        ..SeedReport::default()
    };

    let started = Instant::now();
    let mut out = Chunked {
        store,
        rows: Vec::with_capacity(CHUNK),
    };
    node.for_each(node_db::SUBSTATES, |key, value| {
        report.substates_read += 1;
        let row = match vault_fact(key, value)? {
            None => return Ok(()),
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

    let end = seed_end(tip, epoch_start, &roots).ok_or(SeedFailure::NoEpochStart {
        tip,
        searched: epoch_search,
    })?;
    store.commit(&end)?;
    Ok(report)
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
