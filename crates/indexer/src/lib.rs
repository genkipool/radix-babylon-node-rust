//! The indexer's rules: a stretch of verified receipts becomes one [`Batch`] of absolute writes.
//! The ancestry it learns is written too, so the tables alone are enough to carry on.

mod account_rules;
mod lockers;
pub use lockers::{Pair as LockerPair, locker_pair};
mod metadata;
mod pipeline;

pub use pipeline::{
    DEFAULT_ROUND_WINDOW, Fed, Pipeline, PipelineError, ledger_round, round_at, rounds_known_from,
    seed_end,
};

use radix_common::prelude::*;
use radixd_index_store::kv_entry_value;
use radixd_index_store::{
    Batch, CREATION_ORDER_UNKNOWN, Store, StoreError, Table, blueprint_type_key, decode_nf_entry,
    entity_vault_value, nf_data_key, nf_data_value, nf_entry_value, nf_location_value,
    nf_mint_order_key, nf_mint_value, nf_order_key, nf_order_value, vault_balance_value,
    vault_history_key,
};
use radixd_ingest::{
    Ancestry, AncestryError, ChangeError, FeeError, blueprint_type_writes, burned_ids,
    entity_changes, fee_paid, fungible_vault_changes, minted_ids, nf_data_type_writes,
    nf_data_writes, nf_id_type_writes, non_fungible_changes, non_fungible_vault_changes,
    schema_writes, tip_paid, vault_creation_order, vault_id_changes,
};
use radixd_ingest::{KvWrite, kv_type_writes, kv_writes};
use radixd_ledger_types::LedgerTransactionReceipt;

mod transaction;
use transaction::index_one;

/// Why a stretch cannot be indexed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexError {
    Ancestry(u64, AncestryError),
    Changes(u64, ChangeError),
    Fee(u64, FeeError),
    /// Receipts out of order or with a hole.
    NotConsecutive {
        expected: u64,
        got: u64,
    },
    /// Nothing to index.
    Empty,
    /// The store did not read (an `nf_entry` row), or held a malformed one.
    Store(u64, String),
    /// A substate the receipt wrote does not decode as its partition's (a package's code).
    Substate(u64, String),
}

/// Where a vault's ids were first seen: the rows this stretch wrote, then the store's.
struct NfEntries<'a> {
    store: Option<&'a Store>,
    written: HashMap<Vec<u8>, (u64, u32, bool)>,
    /// Each resource's count of minted ids after this stretch's mints so far.
    minted: HashMap<NodeId, u64>,
    /// Key-value store keys (store ‖ key) first seen in this stretch.
    kv_keys: HashSet<Vec<u8>>,
    /// Each key-value store's count of entries holding a value, after this stretch so far.
    kv_counts: HashMap<NodeId, u64>,
    /// Metadata keys (entity ‖ key) first seen in this stretch.
    meta_keys: HashSet<Vec<u8>>,
    /// Each entity's count of metadata entries holding a value, after this stretch so far.
    meta_counts: HashMap<NodeId, u64>,
    /// Account lockers' entries, stores and vaults learned in this stretch.
    lockers: lockers::Lockers,
}

impl NfEntries<'_> {
    /// How many ids `resource` had minted before the next mint: this stretch's count, or the
    /// count on its last `nf_mint_order` row.
    fn minted(&self, resource: &NodeId, version: u64) -> Result<u64, IndexError> {
        if let Some(count) = self.minted.get(resource) {
            return Ok(*count);
        }
        let Some(store) = self.store else {
            return Ok(0);
        };
        let bad = |e: StoreError| IndexError::Store(version, format!("{e:?}"));
        // Past every key of the resource: its versions are all below u64::MAX.
        let after = [resource.as_bytes(), &[0xff; 8][..]].concat();
        match store
            .last_at_or_before(Table::NfMintOrder, &after)
            .map_err(bad)?
        {
            Some((key, value)) if key.starts_with(resource.as_bytes()) => value
                .as_slice()
                .try_into()
                .map(u64::from_be_bytes)
                .map_err(|_| IndexError::Store(version, "malformed nf_mint_order row".into())),
            _ => Ok(0),
        }
    }

    /// Whether a key-value store key (store ‖ key) was seen before: in this stretch or in the
    /// index.
    fn kv_key_known(&self, key: &[u8], version: u64) -> Result<bool, IndexError> {
        self.key_known(&self.kv_keys, Table::KvKey, key, version)
    }

    /// A key-value store's count of entries holding a value before the next write: this
    /// stretch's, or its last `kv_count` row's.
    fn kv_count(&self, kv: &NodeId, version: u64) -> Result<u64, IndexError> {
        self.count(&self.kv_counts, Table::KvCount, kv, version)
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
        let Some(store) = self.store else {
            return Ok(false);
        };
        Ok(store
            .lookup(table, key)
            .map_err(|e| IndexError::Store(version, format!("{e:?}")))?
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
        let Some(store) = self.store else {
            return Ok(0);
        };
        let bad = |e: StoreError| IndexError::Store(version, format!("{e:?}"));
        let after = [node.as_bytes(), &[0xff; 8][..]].concat();
        match store.last_at_or_before(table, &after).map_err(bad)? {
            Some((key, value)) if key.starts_with(node.as_bytes()) => value
                .as_slice()
                .try_into()
                .map(u64::from_be_bytes)
                .map_err(|_| IndexError::Store(version, format!("malformed {table:?} row"))),
            _ => Ok(0),
        }
    }

    fn get(&self, key: &[u8], version: u64) -> Result<Option<(u64, u32, bool)>, IndexError> {
        if let Some(entry) = self.written.get(key) {
            return Ok(Some(*entry));
        }
        let Some(store) = self.store else {
            return Ok(None);
        };
        let bad = |e: StoreError| IndexError::Store(version, format!("{e:?}"));
        match store.lookup(Table::NfEntry, key).map_err(bad)? {
            None => Ok(None),
            Some(row) => decode_nf_entry(&row)
                .map(Some)
                .ok_or_else(|| IndexError::Store(version, "malformed nf_entry row".into())),
        }
    }
}

fn attos(amount: Decimal) -> [u8; 24] {
    amount.attos().to_le_bytes()
}

fn entity_tx_key(entity: &NodeId, version: u64) -> Vec<u8> {
    [entity.as_bytes(), &version.to_be_bytes()].concat()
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
    store: Option<&Store>,
) -> Result<Batch, IndexError> {
    let (Some((first, _)), Some((last, _))) = (receipts.first(), receipts.last()) else {
        return Err(IndexError::Empty);
    };
    let mut batch = Batch::new(*first, *last);
    let mut entries = NfEntries {
        store,
        written: HashMap::new(),
        minted: HashMap::new(),
        kv_keys: HashSet::new(),
        kv_counts: HashMap::new(),
        meta_keys: HashSet::new(),
        meta_counts: HashMap::new(),
        lockers: lockers::Lockers::default(),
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

fn node_id(bytes: &[u8]) -> Option<NodeId> {
    bytes.try_into().ok().map(NodeId)
}

fn parent_row(value: &[u8]) -> Option<radixd_ingest::Parent> {
    let (partition, parent) = value.split_last()?;
    Some(radixd_ingest::Parent {
        node: node_id(parent)?,
        partition: PartitionNumber(*partition),
    })
}

/// The ancestry links read back from the indexer's own `parent` and `vault_resource` tables.
#[derive(Debug)]
pub struct StoreLookup(pub std::sync::Arc<radixd_index_store::Store>);

impl radixd_ingest::AncestryLookup for StoreLookup {
    fn stored_parent(&self, node: &NodeId) -> Option<radixd_ingest::Parent> {
        // A read error looks like an unknown link: indexing then stops with UnknownOwner.
        parent_row(&self.0.lookup(Table::Parent, node.as_bytes()).ok()??)
    }

    fn stored_resource(&self, vault: &NodeId) -> Option<NodeId> {
        node_id(
            &self
                .0
                .lookup(Table::VaultResource, vault.as_bytes())
                .ok()??,
        )
    }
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
    let result = stretch_batch(receipts, ancestry, Some(store))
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
    Index(IndexError),
    Store(radixd_index_store::StoreError),
}

/// The ancestry as the tables hold it, all in memory (small ledgers and tests; mainnet uses
/// [`store_backed_ancestry`]).
///
/// # Errors
/// The store's, or a row that is not a node id and partition.
pub fn restore_ancestry(
    store: &radixd_index_store::Store,
) -> Result<Ancestry, radixd_index_store::StoreError> {
    let bad = || radixd_index_store::StoreError::Rocks("malformed ancestry row".into());
    let mut ancestry = Ancestry::default();
    for (key, value) in store.scan_prefix(Table::Parent, b"")? {
        let (Some(child), Some(parent)) = (node_id(&key), parent_row(&value)) else {
            return Err(bad());
        };
        ancestry.restore_parent(child, parent);
    }
    for (key, value) in store.scan_prefix(Table::VaultResource, b"")? {
        let (Some(vault), Some(resource)) = (node_id(&key), node_id(&value)) else {
            return Err(bad());
        };
        ancestry.restore_resource(vault, resource);
    }
    Ok(ancestry)
}

#[cfg(test)]
mod tests;
