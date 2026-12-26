//! The indexer's rules: a stretch of verified receipts becomes one [`Batch`] of absolute writes.
//! The ancestry it learns is written too, so the tables alone are enough to carry on.
#![warn(missing_docs)]

mod account_rules;
mod links;
mod lockers;
mod maps;
mod markers;
mod marks;
pub use implicit::implicit_rows;
pub use links::{RowError, StoreLookup, stored_parent};
pub use lockers::{Pair as LockerPair, locker_pair};
pub use maps::{
    AUTHORIZED_DEPOSITORS_MAP, KV_MAP, METADATA_MAP, MapTables, RESOURCE_PREFERENCES_MAP,
    account_rules_map,
};
pub use markers::{all_markers, receipt_markers, transaction_markers};
mod metadata;
mod pipeline;
mod prune;
mod rounds;
mod subintents;
mod substates;
mod sweep;

pub use pipeline::{DEFAULT_ROUND_WINDOW, Fed, Pipeline, PipelineError, seed_end};
pub use role_badges::named_badges;
pub use rounds::{first_round, ledger_round, markers_from, round_at, rounds_known_from, seeded_at};

use radix_common::prelude::*;
use radixd_index_store::{
    BADGES_FROM_GENESIS, Batch, CREATION_ORDER_UNKNOWN, HOLDERS_KNOWN, Rows, SUPPLY_KNOWN, Store,
    StoreError, Table, UPTIME_FROM, UptimeRow, blueprint_type_key, blueprint_type_value,
    decode_nf_entry, decode_u64_value, entity_vault_key, entity_vault_value, first_seen_order_key,
    first_seen_value, history_by_version_key, map_entry_key, marker_key, nf_data_value,
    nf_entry_value, nf_location_value, nf_order_key, nf_order_value, node_entry_key, parent_value,
    schema_row_key, tx_fee_value, u64_value, uptime_key, uptime_row_of, vault_balance_value,
    version_key, versioned_key,
};
use radixd_ingest::{
    Ancestry, AncestryError, ChangeError, FeeError, blueprint_type_writes, burned_ids,
    entity_changes, fee_paid, fungible_vault_changes, minted_ids, nf_data_type_writes,
    nf_data_writes, nf_id_type_writes, non_fungible_changes, non_fungible_vault_changes,
    schema_writes, tip_paid, vault_creation_order, vault_id_changes,
};
use radixd_ingest::{MapWrite, Supply, SupplyError, VaultChange, kv_type_writes, kv_writes};
use radixd_ledger_types::LedgerTransactionReceipt;

mod holders;
mod implicit;
mod role_badges;
mod supply;
mod transaction;
mod uptime;
use transaction::index_one;

/// Why a stretch cannot be indexed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexError {
    /// At this version, a node whose owner cannot be learned.
    Ancestry(u64, AncestryError),
    /// At this version, a balance change that cannot be told.
    Changes(u64, ChangeError),
    /// At this version, a fee that cannot be told.
    Fee(u64, FeeError),
    /// Receipts out of order or with a hole.
    NotConsecutive {
        /// The version that comes next.
        expected: u64,
        /// The version that came.
        got: u64,
    },
    /// Nothing to index.
    Empty,
    /// A resource's mints and burns that do not add up (see [`SupplyError`]).
    Supply(u64, SupplyError),
    /// A validator's emission event that does not decode, or totals past 64 bits.
    Uptime(u64, NodeId),
    /// The store did not read a row (of any table), or held a malformed one.
    Store(u64, String),
    /// A holder's vaults of a resource that add up to less than nothing, or to too much.
    Holding(u64, NodeId),
    /// A substate the receipt wrote does not decode as its partition's (a package's code).
    Substate(u64, String),
}

/// The refusal of a failed read of the store at `version`.
fn bad(version: u64) -> impl Fn(StoreError) -> IndexError {
    move |e| IndexError::Store(version, format!("{e:?}"))
}

/// The refusal of a row of `table` that is not one this index writes.
fn malformed(version: u64, table: Table) -> IndexError {
    IndexError::Store(version, format!("malformed {table:?} row"))
}

/// What this stretch learned so far, read before the store: where each vault's ids were first
/// seen, mint, key-value and metadata counts, lockers and supply totals.
struct StretchState<'a> {
    store: &'a Store,
    written: HashMap<Vec<u8>, (u64, u32, bool)>,
    /// Each resource's count of minted ids after this stretch's mints so far.
    minted: HashMap<NodeId, u64>,
    /// Key-value stores' keys and counts learned in this stretch.
    kv: maps::MapState,
    /// Metadata's keys and counts learned in this stretch.
    metadata: maps::MapState,
    /// Account lockers' entries, stores and vaults learned in this stretch.
    lockers: lockers::Lockers,
    /// Each resource's supply totals after this stretch so far.
    supplies: HashMap<NodeId, Supply>,
    /// Whether the index holds supply totals from genesis (else none are written).
    supply_known: bool,
    /// Each validator's last epochs row after this stretch so far.
    uptimes: HashMap<NodeId, (u64, UptimeRow)>,
    /// Whether the index knows from which epoch it holds uptimes.
    uptime_known: bool,
    /// The badges access rules ask for, learned in this stretch.
    badges: role_badges::Badges,
    /// Whether the index holds those badges from genesis (else none are written).
    badges_known: bool,
    /// Who holds what, learned in this stretch.
    holders: holders::Holders,
    /// Whether the index holds every holder (else none are written).
    holders_known: bool,
}

impl StretchState<'_> {
    /// How many ids `resource` had minted before the next mint: this stretch's count, or the
    /// count on its last `nf_mint_order` row.
    fn minted(&self, resource: &NodeId, version: u64) -> Result<u64, IndexError> {
        self.count(&self.minted, Table::NfMintOrder, resource, version)
    }

    /// What this stretch learned of a counted map collection.
    const fn map(&self, rule: maps::KeyRule) -> &maps::MapState {
        match rule {
            maps::KeyRule::Kv => &self.kv,
            maps::KeyRule::Metadata => &self.metadata,
        }
    }

    const fn map_mut(&mut self, rule: maps::KeyRule) -> &mut maps::MapState {
        match rule {
            maps::KeyRule::Kv => &mut self.kv,
            maps::KeyRule::Metadata => &mut self.metadata,
        }
    }

    /// Whether `key` was seen before: in this stretch (`seen`) or in `table`.
    fn key_known(
        &self,
        seen: &HashSet<Vec<u8>>,
        table: Table,
        key: &[u8],
        version: u64,
    ) -> Result<bool, IndexError> {
        if seen.contains(key) {
            return Ok(true);
        }
        Ok(self
            .store
            .lookup(table, key)
            .map_err(bad(version))?
            .is_some())
    }

    /// A node's count before the next write: this stretch's (`counted`), or its last row's in
    /// `table` (node ‖ version → count).
    fn count(
        &self,
        counted: &HashMap<NodeId, u64>,
        table: Table,
        node: &NodeId,
        version: u64,
    ) -> Result<u64, IndexError> {
        if let Some(count) = counted.get(node) {
            return Ok(*count);
        }
        match self
            .store
            .last_versioned(table, node.as_bytes(), u64::MAX)
            .map_err(bad(version))?
        {
            Some((_, value)) => decode_u64_value(&value).ok_or_else(|| malformed(version, table)),
            None => Ok(0),
        }
    }

    fn get(&self, key: &[u8], version: u64) -> Result<Option<(u64, u32, bool)>, IndexError> {
        if let Some(entry) = self.written.get(key) {
            return Ok(Some(*entry));
        }
        match self
            .store
            .lookup(Table::NfEntry, key)
            .map_err(bad(version))?
        {
            None => Ok(None),
            Some(row) => decode_nf_entry(&row)
                .map(Some)
                .ok_or_else(|| malformed(version, Table::NfEntry)),
        }
    }
}

fn attos(amount: Decimal) -> [u8; 24] {
    amount.attos().to_le_bytes()
}

fn entity_tx_key(entity: &NodeId, version: u64) -> Vec<u8> {
    versioned_key(entity.as_bytes(), version)
}

/// One batch for consecutive transactions `(state version, receipt)`. `store` is the index the
/// batch goes to, for the ids its vaults saw before (`None`: an empty index).
///
/// # Errors
/// Any of [`IndexError`]; the ancestry may then hold links of the failed stretch, so the
/// caller drops it and reloads.
pub fn stretch_batch(
    receipts: &[(u64, LedgerTransactionReceipt)],
    ancestry: &mut Ancestry,
    store: &Store,
) -> Result<Batch, IndexError> {
    let (Some((first, _)), Some((last, _))) = (receipts.first(), receipts.last()) else {
        return Err(IndexError::Empty);
    };
    let mut batch = Batch::new(*first, *last);
    let mut entries = StretchState {
        store,
        written: HashMap::new(),
        minted: HashMap::new(),
        kv: maps::MapState::default(),
        metadata: maps::MapState::default(),
        lockers: lockers::Lockers::default(),
        supplies: HashMap::new(),
        supply_known: marks::known(store, &mut batch, *first, SUPPLY_KNOWN)?,
        uptimes: HashMap::new(),
        uptime_known: uptime::from_genesis(&mut batch, *first),
        badges: role_badges::Badges::default(),
        badges_known: marks::known(store, &mut batch, *first, BADGES_FROM_GENESIS)?,
        holders: holders::Holders::default(),
        holders_known: marks::known(store, &mut batch, *first, HOLDERS_KNOWN)?,
    };
    for (expected, (version, receipt)) in (*first..).zip(receipts) {
        if *version != expected {
            return Err(IndexError::NotConsecutive {
                expected,
                got: *version,
            });
        }
        index_one(&mut batch, *version, receipt, ancestry, &mut entries)?;
    }
    Ok(batch)
}

/// An ancestry that reads older links from `store`, holding at most `cap` of each kind in memory
/// besides those learned since the last commit.
#[must_use]
pub fn store_backed_ancestry(
    store: std::sync::Arc<radixd_index_store::Store>,
    cap: usize,
) -> Ancestry {
    Ancestry::backed_by(std::sync::Arc::new(StoreLookup(store)), cap)
}

/// Indexes a stretch and commits it; the ancestry then lets go of what it learned, or forgets it
/// if the stretch failed.
///
/// # Errors
/// The stretch's or the store's.
pub fn index_and_commit(
    store: &radixd_index_store::Store,
    receipts: &[(u64, LedgerTransactionReceipt)],
    ancestry: &mut Ancestry,
) -> Result<radixd_index_store::Applied, CommitError> {
    let result = stretch_batch(receipts, ancestry, store)
        .map_err(CommitError::Index)
        .and_then(|batch| store.commit(&batch).map_err(CommitError::Store));
    if result.is_ok() {
        ancestry.committed();
    } else {
        ancestry.discard();
    }
    result
}

/// Why [`index_and_commit`] failed.
#[derive(Debug)]
pub enum CommitError {
    /// The stretch cannot be indexed.
    Index(IndexError),
    /// The store refused it or failed.
    Store(radixd_index_store::StoreError),
}

/// The ancestry as the tables hold it, all in memory (small ledgers and tests; mainnet uses
/// [`store_backed_ancestry`]). Tests only (feature `test-support`).
///
/// # Errors
/// The store's, or a row that is not a node id and partition.
#[cfg(any(test, feature = "test-support"))]
pub fn restore_ancestry(
    store: &radixd_index_store::Store,
) -> Result<Ancestry, radixd_index_store::StoreError> {
    let bad = || radixd_index_store::StoreError::Rocks("malformed ancestry row".into());
    let mut ancestry = Ancestry::default();
    for (key, value) in store.scan_prefix(Table::Parent, b"")? {
        let (Some(child), Some(parent)) = (links::node_id(&key), links::parent_row(&value)) else {
            return Err(bad());
        };
        ancestry.restore_parent(child, parent);
    }
    for (key, value) in store.scan_prefix(Table::VaultResource, b"")? {
        let (Some(vault), Some(resource)) = (links::node_id(&key), links::node_id(&value)) else {
            return Err(bad());
        };
        ancestry.restore_resource(vault, resource);
    }
    Ok(ancestry)
}

#[cfg(test)]
mod tests;
