//! Seeds the indexer's tables from the state a node already holds, so a new indexer starts
//! "healthy" at the node's tip instead of replaying the ledger from genesis (owner decision
//! 2026-12-08; the history before the seed comes from the Parquet export, F4).
//!
//! [`rules`] turns the node's rows into the indexer's rows without I/O; [`node_db`] reads the
//! node's RocksDB as a read-only secondary instance (the node keeps running); [`seed`] drives
//! both into a [`Store`].

pub mod node_db;
pub mod rules;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use radix_common::prelude::{EntityType, NodeId};

use radixd_index_store::{
    Store, StoreError, Table, decode_entity_vault, decode_vault_balance, entity_vault_value,
    vault_balance_value,
};
use radixd_indexer::seed_end;
use radixd_ingest::vault_creation_order;
use radixd_ledger_types::{LedgerHashes, RoundInfo, round_update};

use crate::node_db::NodeDb;
use crate::rules::{
    SeedError, SeedRow, VaultFact, ancestry_rows, balance_changed_in, balance_leaf, creation_leaf,
    epoch_start_roots, vault_fact,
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
    pub verify_time: Duration,
    /// Vaults whose place in their creating transaction came from its receipt, and those
    /// whose receipt is pruned (their place stays unknown).
    pub creation_order_known: u64,
    pub creation_order_unknown: u64,
    pub creation_order_time: Duration,
    /// The round the seeded index stands in.
    pub round: Option<RoundInfo>,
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

    let started = Instant::now();
    verify_balance_versions(node, store, &mut report)?;
    report.verify_time = started.elapsed();

    let started = Instant::now();
    fill_creation_order(node, store, &mut report)?;
    report.creation_order_time = started.elapsed();

    let (round_version, round) = last_round(node, tip, epoch_search)?;
    report.round = Some(round);
    let end = seed_end(tip, epoch_start, &roots, (round_version, &round)).ok_or(
        SeedFailure::NoEpochStart {
            tip,
            searched: epoch_search,
        },
    )?;
    store.commit(&end)?;
    Ok(report)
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

fn decoded_receipt(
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
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut by_version: BTreeMap<u64, Vec<(NodeId, [u8; 24])>> = BTreeMap::new();
    for (vault, value) in store.scan_prefix(Table::VaultBalance, b"")? {
        let vault =
            NodeId(vault.as_slice().try_into().map_err(|_| {
                SeedFailure::NodeLayout("a vault_balance key is not a node id".into())
            })?);
        let (attos, version) = decode_vault_balance(&value)
            .ok_or_else(|| SeedFailure::NodeLayout("a malformed vault_balance value".into()))?;
        by_version.entry(version).or_default().push((vault, attos));
    }
    let mut out = Chunked {
        store,
        rows: Vec::with_capacity(CHUNK),
    };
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
                None => report.balance_versions_unverifiable += 1,
            }
        }
    }
    out.flush()?;
    Ok(())
}

/// Fills in each vault's place among the vaults its creating transaction created, from that
/// receipt (each read once); where the receipt is pruned the place stays unknown.
fn fill_creation_order(
    node: &NodeDb,
    store: &Store,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut by_version: BTreeMap<u64, Vec<(Vec<u8>, NodeId)>> = BTreeMap::new();
    for (key, value) in store.scan_prefix(Table::EntityVault, b"")? {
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
    let mut out = Chunked {
        store,
        rows: Vec::with_capacity(CHUNK),
    };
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
    out.flush()?;
    Ok(())
}
