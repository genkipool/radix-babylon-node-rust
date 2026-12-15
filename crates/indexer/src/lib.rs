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

/// The writes of one transaction.
fn index_one(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    ancestry: &mut Ancestry,
    entries: &mut NfEntries<'_>,
) -> Result<(), IndexError> {
    let learned = ancestry
        .learn_from(receipt)
        .map_err(|e| IndexError::Ancestry(version, e))?;
    for (child, parent) in learned.parents {
        let value = [parent.node.as_bytes(), &[parent.partition.0]].concat();
        batch.put(Table::Parent, child.as_bytes().to_vec(), value);
    }
    for (vault, resource) in learned.resources {
        batch.put(
            Table::VaultResource,
            vault.as_bytes().to_vec(),
            resource.as_bytes().to_vec(),
        );
    }
    let fee = fee_paid(receipt).map_err(|e| IndexError::Fee(version, e))?;
    if !fee.is_zero() {
        let tip = tip_paid(receipt).map_err(|e| IndexError::Fee(version, e))?;
        batch.put(
            Table::TxFee,
            version.to_be_bytes().to_vec(),
            [attos(fee), attos(tip)].concat(),
        );
    }
    let balance = |e| IndexError::Changes(version, ChangeError::Balance(e));
    let mut vaults = fungible_vault_changes(receipt).map_err(balance)?;
    vaults.extend(non_fungible_vault_changes(receipt).map_err(balance)?);
    let creation_order = vault_creation_order(receipt)
        .map_err(|e| IndexError::Changes(version, ChangeError::Balance(e)))?;
    for (vault, change) in vaults {
        match change.new {
            Some(amount) => {
                batch.put(
                    Table::VaultBalance,
                    vault.as_bytes().to_vec(),
                    vault_balance_value(attos(amount), version),
                );
                batch.put(
                    Table::VaultHistory,
                    vault_history_key(vault.as_bytes(), version),
                    attos(amount).to_vec(),
                );
                batch.put(
                    Table::HistoryByVersion,
                    [&version.to_be_bytes()[..], vault.as_bytes()].concat(),
                    Vec::new(),
                );
            }
            None => {
                batch.delete(Table::VaultBalance, vault.as_bytes().to_vec());
                batch.put(
                    Table::VaultHistory,
                    vault_history_key(vault.as_bytes(), version),
                    Vec::new(),
                );
                batch.put(
                    Table::HistoryByVersion,
                    [&version.to_be_bytes()[..], vault.as_bytes()].concat(),
                    Vec::new(),
                );
            }
        }
        if change.previous.is_none() {
            let owner = ancestry.global_root(&vault).ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownOwner(vault),
            ))?;
            let resource = ancestry.resource_of(&vault).ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownResource(vault),
            ))?;
            batch.put(
                Table::EntityVault,
                [owner.as_bytes(), resource.as_bytes(), vault.as_bytes()].concat(),
                entity_vault_value(
                    version,
                    creation_order
                        .get(&vault)
                        .copied()
                        .unwrap_or(CREATION_ORDER_UNKNOWN),
                ),
            );
        }
    }
    index_vault_ids(batch, version, receipt, entries)?;
    index_locations(batch, version, receipt, ancestry)?;
    index_mints(batch, version, receipt, entries)?;
    index_data(batch, version, receipt)?;
    let kv = index_kv(batch, version, receipt, entries)?;
    lockers::index_lockers(
        batch,
        (version, receipt),
        &kv,
        entries.store,
        &mut entries.lockers,
    )?;
    metadata::index_metadata(batch, version, receipt, entries)?;
    metadata::index_substates(batch, version, receipt)?;
    account_rules::index_account_rules(batch, version, receipt)?;
    let mut touched: IndexSet<NodeId> = index_set_new();
    for c in entity_changes(receipt, ancestry).map_err(|e| IndexError::Changes(version, e))? {
        touched.insert(c.entity);
    }
    for c in non_fungible_changes(receipt, ancestry).map_err(|e| IndexError::Changes(version, e))? {
        touched.insert(c.entity);
    }
    for entity in touched {
        batch.put(Table::EntityTx, entity_tx_key(&entity, version), Vec::new());
    }
    Ok(())
}

/// The ids that entered and left non-fungible vaults: an id first seen in a vault gets its
/// place, kept for good; every change sets whether the vault holds it.
fn index_vault_ids(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut NfEntries<'_>,
) -> Result<(), IndexError> {
    let mut next_place = 0u32;
    for change in vault_id_changes(receipt).map_err(|e| IndexError::Changes(version, e))? {
        let key = [change.vault.as_bytes(), &change.key[..]].concat();
        let (first_seen, place) = match entries.get(&key, version)? {
            Some((first_seen, place, _)) => (first_seen, place),
            None => {
                let place = next_place;
                next_place = next_place.saturating_add(1);
                (version, place)
            }
        };
        batch.put(
            Table::NfEntry,
            key.clone(),
            nf_entry_value(first_seen, place, change.deposited),
        );
        batch.put(
            Table::NfOrder,
            nf_order_key(change.vault.as_bytes(), first_seen, place),
            nf_order_value(change.deposited, &change.key),
        );
        entries
            .written
            .insert(key, (first_seen, place, change.deposited));
    }
    Ok(())
}

/// Where each id went: the vault it entered (its resource the vault's), or burned. A burn
/// comes after the deposits of the same transaction, so it wins.
fn index_locations(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    ancestry: &Ancestry,
) -> Result<(), IndexError> {
    for change in vault_id_changes(receipt).map_err(|e| IndexError::Changes(version, e))? {
        if !change.deposited {
            continue;
        }
        let resource = ancestry
            .resource_of(&change.vault)
            .ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownResource(change.vault),
            ))?;
        batch.put(
            Table::NfLocation,
            [resource.as_bytes(), &change.key[..]].concat(),
            nf_location_value(version, Some(change.vault.as_bytes())),
        );
    }
    for (resource, key) in burned_ids(receipt).map_err(|e| IndexError::Changes(version, e))? {
        batch.put(
            Table::NfLocation,
            [resource.as_bytes(), &key[..]].concat(),
            nf_location_value(version, None),
        );
    }
    Ok(())
}

/// The ids minted, each with its place among this transaction's mints (the receipt's order)
/// and its resource's count of minted ids with it.
fn index_mints(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut NfEntries<'_>,
) -> Result<(), IndexError> {
    let minted = minted_ids(receipt).map_err(|e| IndexError::Changes(version, e))?;
    for (place, (resource, key)) in (0u32..).zip(minted) {
        let count = entries.minted(&resource, version)? + 1;
        entries.minted.insert(resource, count);
        batch.put(
            Table::NfMint,
            [resource.as_bytes(), &key[..]].concat(),
            nf_mint_value(version, place),
        );
        batch.put(
            Table::NfMintOrder,
            nf_mint_order_key(resource.as_bytes(), version, place, &key),
            count.to_be_bytes().to_vec(),
        );
    }
    Ok(())
}

/// Each key-value store write: the entry's new state, a key's first sighting and place, the
/// store's count of entries holding a value when it changes, and new stores' types.
fn index_kv(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut NfEntries<'_>,
) -> Result<Vec<KvWrite>, IndexError> {
    let mut deltas: Vec<(NodeId, i64)> = Vec::new();
    let mut place = 0u32;
    let writes = kv_writes(receipt).map_err(|e| IndexError::Changes(version, e))?;
    for write in &writes {
        let store_key = [write.store.as_bytes(), &write.key[..]].concat();
        batch.put(
            Table::KvEntry,
            [&store_key[..], &version.to_be_bytes()].concat(),
            kv_entry_value(write.value.as_deref(), write.locked),
        );
        if write.created && !entries.kv_key_known(&store_key, version)? {
            batch.put(
                Table::KvKey,
                store_key.clone(),
                nf_mint_value(version, place),
            );
            batch.put(
                Table::KvKeyOrder,
                nf_mint_order_key(write.store.as_bytes(), version, place, &write.key),
                Vec::new(),
            );
            entries.kv_keys.insert(store_key);
            place += 1;
        }
        if write.delta != 0 {
            match deltas.iter_mut().find(|(s, _)| *s == write.store) {
                Some((_, d)) => *d += i64::from(write.delta),
                None => deltas.push((write.store, i64::from(write.delta))),
            }
        }
    }
    for (kv, delta) in deltas {
        if delta == 0 {
            continue;
        }
        let before = entries.kv_count(&kv, version)?;
        let after = before
            .checked_add_signed(delta)
            .ok_or_else(|| IndexError::Store(version, format!("{kv:?}: count below zero")))?;
        entries.kv_counts.insert(kv, after);
        batch.put(
            Table::KvCount,
            [kv.as_bytes(), &version.to_be_bytes()[..]].concat(),
            after.to_be_bytes().to_vec(),
        );
    }
    for (kv, types) in kv_type_writes(receipt) {
        batch.put(
            Table::KvType,
            kv.as_bytes().to_vec(),
            scrypto_encode(&types).unwrap_or_default(),
        );
    }
    Ok(writes)
}

/// Each id's data as written, and the schemas, blueprint types and resource data types that
/// let it be read as the Gateway writes it.
fn index_data(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
) -> Result<(), IndexError> {
    for (resource, id, payload) in
        nf_data_writes(receipt).map_err(|e| IndexError::Changes(version, e))?
    {
        batch.put(
            Table::NfData,
            nf_data_key(resource.as_bytes(), &id, version),
            nf_data_value(payload.as_deref()),
        );
    }
    for (node, hash, schema) in schema_writes(receipt) {
        batch.put(
            Table::Schema,
            [node.as_bytes(), &hash.0.0[..]].concat(),
            schema,
        );
    }
    for (package, blueprint, name, ScopedTypeId(hash, type_id)) in blueprint_type_writes(receipt) {
        batch.put(
            Table::BlueprintType,
            blueprint_type_key(package.as_bytes(), &blueprint, &name),
            [&hash.0.0[..], &scrypto_encode(&type_id).unwrap_or_default()].concat(),
        );
    }
    for (resource, id_type) in nf_id_type_writes(receipt) {
        batch.put(
            Table::NfIdType,
            resource.as_bytes().to_vec(),
            scrypto_encode(&id_type).unwrap_or_default(),
        );
    }
    for (resource, data_type) in nf_data_type_writes(receipt) {
        batch.put(
            Table::NfDataType,
            resource.as_bytes().to_vec(),
            scrypto_encode(&data_type).unwrap_or_default(),
        );
    }
    Ok(())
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
mod tests {
    use radixd_ledger_types::{
        ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    };

    use super::*;

    fn empty_receipt() -> LedgerTransactionReceipt {
        LedgerTransactionReceipt {
            outcome: LedgerTransactionOutcome::Success,
            state_changes: LedgerStateChanges {
                partition_level_changes: ByPartition {
                    by_node_id: index_map_new(),
                },
                substate_level_changes: BySubstate {
                    by_node_id: index_map_new(),
                },
            },
            application_events: vec![],
        }
    }

    #[test]
    fn nothing_or_a_hole_is_refused() {
        let mut a = Ancestry::default();
        assert_eq!(stretch_batch(&[], &mut a, None), Err(IndexError::Empty));
        let r = empty_receipt();
        let holes = [(5, r.clone()), (7, r)];
        assert_eq!(
            stretch_batch(&holes, &mut a, None),
            Err(IndexError::NotConsecutive {
                expected: 6,
                got: 7
            })
        );
    }

    fn node(kind: EntityType, n: u8) -> NodeId {
        let mut bytes = [n; NodeId::LENGTH];
        bytes[0] = kind as u8;
        NodeId(bytes)
    }

    /// A receipt moving ids `(n, deposited)` in and out of `vault`.
    fn ids(vault: NodeId, changes: &[(u64, bool)]) -> LedgerTransactionReceipt {
        use radixd_ledger_types::SubstateChangeAction::{Create, Delete};
        let mut r = empty_receipt();
        let mut keys = index_map_new();
        for (n, deposited) in changes {
            let key = SubstateKey::Map(scrypto_encode(&NonFungibleLocalId::integer(*n)).unwrap());
            let unit = vec![0x5c, 0x21, 0x00];
            let change = if *deposited {
                Create { new: unit }
            } else {
                Delete { previous: unit }
            };
            keys.insert(key, change);
        }
        let mut parts = index_map_new();
        parts.insert(PartitionNumber(65), keys);
        r.state_changes
            .substate_level_changes
            .by_node_id
            .insert(vault, parts);
        r
    }

    /// (first seen, place, held, id) of the vault's ids, newest first.
    fn order(store: &Store, vault: &NodeId) -> Vec<(u64, u32, bool, NonFungibleLocalId)> {
        store
            .scan_prefix_rev(Table::NfOrder, vault.as_bytes(), None, 100)
            .unwrap()
            .into_iter()
            .map(|(key, value)| {
                let first = u64::from_be_bytes(key[30..38].try_into().unwrap());
                let place = u32::from_be_bytes(key[38..42].try_into().unwrap());
                let (held, id) = radixd_index_store::decode_nf_order_value(&value).unwrap();
                (first, place, held, scrypto_decode(id).unwrap())
            })
            .collect()
    }

    #[test]
    fn an_id_keeps_its_first_place_in_a_vault_when_it_leaves_and_comes_back() {
        #![allow(clippy::unwrap_used, reason = "test")]
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let owner = node(EntityType::GlobalAccount, 1);
        let resource = node(EntityType::GlobalNonFungibleResourceManager, 2);
        let vault = node(EntityType::InternalNonFungibleVault, 3);
        let mut a = Ancestry::default();
        a.seed_vault(
            vault,
            radixd_ingest::Parent {
                node: owner,
                partition: PartitionNumber(64),
            },
            resource,
        );
        // 10: #7 and #3 arrive, in that order; 11: #7 leaves.
        let first = [
            (10, ids(vault, &[(7, true), (3, true)])),
            (11, ids(vault, &[(7, false)])),
        ];
        store
            .commit(&stretch_batch(&first, &mut a, Some(&store)).unwrap())
            .unwrap();
        // 12, another stretch: #7 comes back and #9 arrives.
        let second = [(12, ids(vault, &[(9, true), (7, true)]))];
        store
            .commit(&stretch_batch(&second, &mut a, Some(&store)).unwrap())
            .unwrap();
        let id = NonFungibleLocalId::integer;
        assert_eq!(
            order(&store, &vault),
            vec![
                (12, 0, true, id(9)),
                (10, 1, true, id(3)),
                (10, 0, true, id(7)),
            ]
        );
        // Without the store the stretch cannot know #7 was seen before.
        let fresh = stretch_batch(&second, &mut a, None).unwrap();
        assert!(fresh.puts().iter().any(|(t, k, _)| *t == Table::NfOrder
            && k[30..38] == 12u64.to_be_bytes()
            && k[38..42] == 1u32.to_be_bytes()));
    }

    /// A receipt burning id `n` of `resource`: its data entry emptied and locked
    /// (`V1 { value: None, lock_status: Locked }`, built from plain SBOR values).
    fn burn(resource: NodeId, n: u64) -> LedgerTransactionReceipt {
        use radixd_ledger_types::SubstateChangeAction::Update;
        let unit = |d| ScryptoValue::Enum {
            discriminator: d,
            fields: vec![],
        };
        let tombstone = scrypto_encode(&ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![ScryptoValue::Tuple {
                fields: vec![unit(0), unit(1)],
            }],
        })
        .unwrap();
        let mut r = empty_receipt();
        let mut keys = index_map_new();
        keys.insert(
            SubstateKey::Map(scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()),
            Update {
                new: tombstone,
                previous: vec![0x5c, 0x21, 0x00],
            },
        );
        let mut parts = index_map_new();
        parts.insert(PartitionNumber(65), keys);
        r.state_changes
            .substate_level_changes
            .by_node_id
            .insert(resource, parts);
        r
    }

    #[test]
    fn an_id_s_location_is_the_vault_it_last_entered_or_its_burn() {
        #![allow(clippy::unwrap_used, reason = "test")]
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let owner = node(EntityType::GlobalAccount, 1);
        let resource = node(EntityType::GlobalNonFungibleResourceManager, 2);
        let (v1, v2) = (
            node(EntityType::InternalNonFungibleVault, 3),
            node(EntityType::InternalNonFungibleVault, 4),
        );
        let mut a = Ancestry::default();
        for vault in [v1, v2] {
            a.seed_vault(
                vault,
                radixd_ingest::Parent {
                    node: owner,
                    partition: PartitionNumber(64),
                },
                resource,
            );
        }
        // 20: #1 and #2 into v1; 21: #1 to v2; 22: #2 leaves v1 and is burned.
        let mut burned = burn(resource, 2);
        burned
            .state_changes
            .substate_level_changes
            .by_node_id
            .extend(
                ids(v1, &[(2, false)])
                    .state_changes
                    .substate_level_changes
                    .by_node_id,
            );
        let mut moved = ids(v2, &[(1, true)]);
        moved
            .state_changes
            .substate_level_changes
            .by_node_id
            .extend(
                ids(v1, &[(1, false)])
                    .state_changes
                    .substate_level_changes
                    .by_node_id,
            );
        let stretch = [
            (20, ids(v1, &[(1, true), (2, true)])),
            (21, moved),
            (22, burned),
        ];
        store
            .commit(&stretch_batch(&stretch, &mut a, Some(&store)).unwrap())
            .unwrap();
        let location = |n: u64| {
            let key = [
                resource.as_bytes(),
                &scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()[..],
            ]
            .concat();
            radixd_index_store::decode_nf_location(
                &store.lookup(Table::NfLocation, &key).unwrap().unwrap(),
            )
            .unwrap()
        };
        assert_eq!(location(1), (21, Some(v2.0)));
        assert_eq!(location(2), (22, None));
    }

    /// Adds to `receipt` a blueprint definition of `package` naming `ticket`, and `nft`'s
    /// `TypeInfo` with `data_type`.
    fn add_types(
        receipt: &mut LedgerTransactionReceipt,
        (nft, package): (NodeId, NodeId),
        ticket: ScopedTypeId,
        data_type: GenericSubstitution,
    ) {
        use radix_engine_interface::blueprints::package::BlueprintVersionKey;
        use radixd_ledger_types::SubstateChangeAction::Create;
        let as_value = |bytes: Vec<u8>| scrypto_decode::<ScryptoValue>(&bytes).unwrap();
        let v1 = |bytes| ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![as_value(bytes)],
        };
        let kv = |value: ScryptoValue| {
            scrypto_encode(&ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![ScryptoValue::Tuple {
                    fields: vec![
                        ScryptoValue::Enum {
                            discriminator: 1,
                            fields: vec![value],
                        },
                        ScryptoValue::Enum {
                            discriminator: 0,
                            fields: vec![],
                        },
                    ],
                }],
            })
            .unwrap()
        };
        let (definition, info) = type_fixtures(ticket, data_type);
        let mut defined = index_map_new();
        defined.insert(
            SubstateKey::Map(scrypto_encode(&BlueprintVersionKey::new_default("Shop")).unwrap()),
            Create {
                new: kv(v1(scrypto_encode(&definition).unwrap())),
            },
        );
        let mut package_parts = index_map_new();
        package_parts.insert(PartitionNumber(65), defined);
        receipt
            .state_changes
            .substate_level_changes
            .by_node_id
            .insert(package, package_parts);
        let mut type_info = index_map_new();
        type_info.insert(
            SubstateKey::Field(0),
            Create {
                new: scrypto_encode(&v1(scrypto_encode(&info).unwrap())).unwrap(),
            },
        );
        receipt
            .state_changes
            .substate_level_changes
            .by_node_id
            .get_mut(&nft)
            .unwrap()
            .insert(PartitionNumber(0), type_info);
        let mut id_type = index_map_new();
        id_type.insert(
            SubstateKey::Field(0),
            Create {
                new: scrypto_encode(&ScryptoValue::Enum {
                    discriminator: 0,
                    fields: vec![ScryptoValue::Tuple {
                        fields: vec![
                            v1(vec![0x5c, 0x22, 0x02, 0x00]),
                            as_value(vec![0x5c, 0x22, 0x00, 0x00]),
                        ],
                    }],
                })
                .unwrap(),
            },
        );
        receipt
            .state_changes
            .substate_level_changes
            .by_node_id
            .get_mut(&nft)
            .unwrap()
            .insert(PartitionNumber(64), id_type);
    }

    /// A receipt writing `changes` to key-value store entries (store, key byte, change).
    fn kv_receipt(
        changes: Vec<(NodeId, u8, radixd_ledger_types::SubstateChangeAction)>,
    ) -> LedgerTransactionReceipt {
        let mut r = empty_receipt();
        for (kv, key, change) in changes {
            r.state_changes
                .substate_level_changes
                .by_node_id
                .entry(kv)
                .or_insert_with(index_map_new)
                .entry(PartitionNumber(64))
                .or_insert_with(index_map_new)
                .insert(SubstateKey::Map(scrypto_encode(&key).unwrap()), change);
        }
        r
    }

    #[test]
    fn kv_entries_keep_their_history_first_sighting_and_the_store_s_count() {
        #![allow(clippy::unwrap_used, reason = "test")]
        use radixd_index_store::{decode_kv_entry, decode_nf_mint};
        use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let a = node(EntityType::InternalKeyValueStore, 3);
        let b = node(EntityType::InternalKeyValueStore, 4);
        let key = |n: u8| scrypto_encode(&n).unwrap();
        let e = |v: Option<u8>| kv_entry(v);
        let stretch = |receipts: &[(u64, LedgerTransactionReceipt)]| {
            store
                .commit(&stretch_batch(receipts, &mut Ancestry::default(), Some(&store)).unwrap())
                .unwrap();
        };
        stretch(&[
            // 10: a gets keys 1 and 2, b gets 7.
            (
                10,
                kv_receipt(vec![
                    (a, 1, Create { new: e(Some(1)) }),
                    (b, 7, Create { new: e(Some(7)) }),
                    (a, 2, Create { new: e(Some(2)) }),
                ]),
            ),
            // 11: a's key 1 and b's key 7 removed; 12: b's key 7 back, in the same stretch.
            (
                11,
                kv_receipt(vec![
                    (
                        a,
                        1,
                        Delete {
                            previous: e(Some(1)),
                        },
                    ),
                    (
                        b,
                        7,
                        Delete {
                            previous: e(Some(7)),
                        },
                    ),
                ]),
            ),
            (12, kv_receipt(vec![(b, 7, Create { new: e(Some(8)) })])),
        ]);
        stretch(&[
            // 13 (another stretch): key 1 back, key 2 emptied: the count stays.
            (
                13,
                kv_receipt(vec![
                    (a, 1, Create { new: e(Some(5)) }),
                    (
                        a,
                        2,
                        Update {
                            new: e(None),
                            previous: e(Some(2)),
                        },
                    ),
                ]),
            ),
        ]);
        let entry = |kv: &NodeId, n: u8, v: u64| {
            store
                .lookup(
                    Table::KvEntry,
                    &[kv.as_bytes(), &key(n)[..], &v.to_be_bytes()].concat(),
                )
                .unwrap()
                .map(|row| {
                    let (value, locked) = decode_kv_entry(&row).unwrap();
                    (value.map(<[u8]>::to_vec), locked)
                })
        };
        assert_eq!(entry(&a, 1, 10), Some((Some(vec![0x5c, 0x07, 1]), false)));
        assert_eq!(entry(&a, 1, 11), Some((None, false)));
        assert_eq!(entry(&a, 1, 13), Some((Some(vec![0x5c, 0x07, 5]), false)));
        assert_eq!(entry(&a, 2, 13), Some((None, true)));
        // First sightings: a's key 1 and b's key 7 keep 10 though created again; places count new keys
        // across stores, in the receipt's order (grouped by store).
        let first = |kv: &NodeId, n: u8| {
            decode_nf_mint(
                &store
                    .lookup(Table::KvKey, &[kv.as_bytes(), &key(n)[..]].concat())
                    .unwrap()
                    .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(
            [first(&a, 1), first(&b, 7), first(&a, 2)],
            [(10, 0), (10, 2), (10, 1)]
        );
        let order: Vec<Vec<u8>> = store
            .scan_prefix(Table::KvKeyOrder, a.as_bytes())
            .unwrap()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(
            order,
            [
                nf_mint_order_key(a.as_bytes(), 10, 0, &key(1)),
                nf_mint_order_key(a.as_bytes(), 10, 1, &key(2)),
            ]
        );
        // Counts: a 2 at 10, 1 at 11, 1 at 13 (+1 -1: no row); b 1, 0, 1.
        let counts = |kv: &NodeId| -> Vec<(u64, u64)> {
            store
                .scan_prefix(Table::KvCount, kv.as_bytes())
                .unwrap()
                .into_iter()
                .map(|(k, v)| {
                    (
                        u64::from_be_bytes(k[30..].try_into().unwrap()),
                        u64::from_be_bytes(v.try_into().unwrap()),
                    )
                })
                .collect()
        };
        assert_eq!(counts(&a), [(10, 2), (11, 1)]);
        assert_eq!(counts(&b), [(10, 1), (11, 0), (12, 1)]);
    }

    #[test]
    fn a_new_key_value_store_s_types_are_kept() {
        #![allow(clippy::unwrap_used, reason = "test")]
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let kv = node(EntityType::InternalKeyValueStore, 3);
        let sub = |n: u8| {
            GenericSubstitution::Local(ScopedTypeId(
                SchemaHash(Hash([n; 32])),
                LocalTypeId::SchemaLocalIndex(usize::from(n)),
            ))
        };
        let value_of = |s: &GenericSubstitution| {
            scrypto_decode::<ScryptoValue>(&scrypto_encode(s).unwrap()).unwrap()
        };
        // KeyValueStore(KeyValueStoreInfo { { key, value, allow ownership } }).
        let info = scrypto_encode(&ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![ScryptoValue::Tuple {
                fields: vec![ScryptoValue::Tuple {
                    fields: vec![
                        value_of(&sub(1)),
                        value_of(&sub(2)),
                        ScryptoValue::Bool { value: false },
                    ],
                }],
            }],
        })
        .unwrap();
        let mut r = empty_receipt();
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(kv)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(0))
            .or_insert_with(index_map_new)
            .insert(
                SubstateKey::Field(0),
                radixd_ledger_types::SubstateChangeAction::Create { new: info },
            );
        store
            .commit(&stretch_batch(&[(10, r)], &mut Ancestry::default(), Some(&store)).unwrap())
            .unwrap();
        assert_eq!(
            store.lookup(Table::KvType, kv.as_bytes()).unwrap(),
            Some(scrypto_encode(&(sub(1), sub(2))).unwrap())
        );
    }

    /// A blueprint definition naming `ticket`, and a resource's object info whose data type is
    /// `data_type`.
    fn type_fixtures(
        ticket: ScopedTypeId,
        data_type: GenericSubstitution,
    ) -> (
        radix_engine_interface::blueprints::package::BlueprintDefinition,
        radix_engine_interface::types::ObjectInfo,
    ) {
        use radix_engine_interface::blueprints::package::{
            BlueprintDefinition, BlueprintInterface, BlueprintType, BlueprintVersion,
            IndexedStateSchema,
        };
        use radix_engine_interface::types::{
            BlueprintInfo, ObjectInfo, ObjectType, OuterObjectInfo,
        };
        let definition = BlueprintDefinition {
            interface: BlueprintInterface {
                blueprint_type: BlueprintType::Outer,
                is_transient: false,
                generics: vec![],
                feature_set: index_set_new(),
                state: IndexedStateSchema {
                    fields: None,
                    collections: vec![],
                    num_logical_partitions: 0,
                },
                functions: index_map_new(),
                events: index_map_new(),
                types: [("Ticket".to_string(), ticket)].into_iter().collect(),
            },
            function_exports: index_map_new(),
            hook_exports: index_map_new(),
        };
        let info = ObjectInfo {
            blueprint_info: BlueprintInfo {
                blueprint_id: BlueprintId::new(&RESOURCE_PACKAGE, "NonFungibleResourceManager"),
                blueprint_version: BlueprintVersion::default(),
                outer_obj_info: OuterObjectInfo::None,
                features: index_set_new(),
                generic_substitutions: vec![data_type],
            },
            object_type: ObjectType::Global {
                modules: index_map_new(),
            },
        };
        (definition, info)
    }

    /// A key-value entry substate holding a `u8` (unlocked), or empty and locked (burned).
    fn kv_entry(value: Option<u8>) -> Vec<u8> {
        let unit = |d| ScryptoValue::Enum {
            discriminator: d,
            fields: vec![],
        };
        let (option, lock) = value.map_or((unit(0), unit(1)), |v| {
            let some = ScryptoValue::Enum {
                discriminator: 1,
                fields: vec![ScryptoValue::U8 { value: v }],
            };
            (some, unit(0))
        });
        scrypto_encode(&ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![ScryptoValue::Tuple {
                fields: vec![option, lock],
            }],
        })
        .unwrap()
    }

    /// A receipt minting `ns` of `resource`, in that order (created data entries).
    fn mint(resource: NodeId, ns: &[u64]) -> LedgerTransactionReceipt {
        let mut r = empty_receipt();
        let mut keys = index_map_new();
        for n in ns {
            keys.insert(
                SubstateKey::Map(scrypto_encode(&NonFungibleLocalId::integer(*n)).unwrap()),
                radixd_ledger_types::SubstateChangeAction::Create {
                    new: kv_entry(Some(1)),
                },
            );
        }
        let mut parts = index_map_new();
        parts.insert(PartitionNumber(65), keys);
        r.state_changes
            .substate_level_changes
            .by_node_id
            .insert(resource, parts);
        r
    }

    #[test]
    fn mints_are_kept_in_order_with_each_resource_s_running_count() {
        #![allow(clippy::unwrap_used, reason = "test")]
        use radixd_index_store::{decode_nf_mint, decode_nf_mint_order_key};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let (a, b, c) = (
            node(EntityType::GlobalNonFungibleResourceManager, 2),
            node(EntityType::GlobalNonFungibleResourceManager, 5),
            node(EntityType::GlobalNonFungibleResourceManager, 9),
        );
        let mut ancestry = Ancestry::default();
        // Two stretches, so the second counts on from the store.
        let mut both = mint(a, &[7]);
        both.state_changes.substate_level_changes.by_node_id.extend(
            mint(b, &[1])
                .state_changes
                .substate_level_changes
                .by_node_id,
        );
        for stretch in [
            vec![(10, mint(a, &[3, 1])), (11, both)],
            vec![
                (12, mint(a, &[2])),
                (13, mint(b, &[4, 9])),
                (14, mint(c, &[1])),
            ],
        ] {
            store
                .commit(&stretch_batch(&stretch, &mut ancestry, Some(&store)).unwrap())
                .unwrap();
        }
        let order = |resource: NodeId| -> Vec<(u64, u32, u64, u64)> {
            store
                .scan_prefix(Table::NfMintOrder, resource.as_bytes())
                .unwrap()
                .into_iter()
                .map(|(key, value)| {
                    let (_, version, place, id) = decode_nf_mint_order_key(&key).unwrap();
                    let NonFungibleLocalId::Integer(n) = scrypto_decode(id).unwrap() else {
                        unreachable!()
                    };
                    (
                        version,
                        place,
                        n.value(),
                        u64::from_be_bytes(value.try_into().unwrap()),
                    )
                })
                .collect()
        };
        // (version, place in the receipt's mints, id, minted so far).
        assert_eq!(
            order(a),
            [(10, 0, 3, 1), (10, 1, 1, 2), (11, 0, 7, 3), (12, 0, 2, 4)]
        );
        assert_eq!(order(b), [(11, 1, 1, 1), (13, 0, 4, 2), (13, 1, 9, 3)]);
        // A resource's first mint counts from nothing, whatever resource precedes it.
        assert_eq!(order(c), [(14, 0, 1, 1)]);
        let minted_at = |resource: NodeId, n: u64| {
            let key = [
                resource.as_bytes(),
                &scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()[..],
            ]
            .concat();
            decode_nf_mint(&store.lookup(Table::NfMint, &key).unwrap().unwrap()).unwrap()
        };
        assert_eq!(minted_at(a, 1), (10, 1));
        assert_eq!(minted_at(b, 1), (11, 1));
        assert_eq!(minted_at(b, 9), (13, 1));
    }

    #[test]
    fn data_writes_and_schemas_are_kept_by_version() {
        #![allow(clippy::unwrap_used, reason = "test")]
        use radixd_index_store::{decode_nf_data, nf_data_key};
        use radixd_ledger_types::SubstateChangeAction::{Create, Update};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
        let id = scrypto_encode(&NonFungibleLocalId::integer(1)).unwrap();
        let entry = kv_entry;
        let writing = |change| {
            let mut r = empty_receipt();
            let mut keys = index_map_new();
            keys.insert(SubstateKey::Map(id.clone()), change);
            let mut parts = index_map_new();
            parts.insert(PartitionNumber(65), keys);
            r.state_changes
                .substate_level_changes
                .by_node_id
                .insert(nft, parts);
            r
        };
        let hash = SchemaHash(Hash([5; 32]));
        let mut minted = writing(Create {
            new: entry(Some(7)),
        });
        let mut schemas = index_map_new();
        schemas.insert(
            SubstateKey::Map(scrypto_encode(&hash).unwrap()),
            Create {
                new: entry(Some(3)),
            },
        );
        minted
            .state_changes
            .substate_level_changes
            .by_node_id
            .get_mut(&nft)
            .unwrap()
            .insert(PartitionNumber(1), schemas);
        let burned = writing(Update {
            new: entry(None),
            previous: entry(Some(7)),
        });
        // The same receipt names a blueprint's type and the resource's data type.
        let package = node(EntityType::GlobalPackage, 4);
        let ticket = ScopedTypeId(hash, LocalTypeId::SchemaLocalIndex(2));
        let data_type = GenericSubstitution::Local(ticket);
        add_types(&mut minted, (nft, package), ticket, data_type.clone());
        store
            .commit(
                &stretch_batch(
                    &[(10, minted), (11, burned)],
                    &mut Ancestry::default(),
                    Some(&store),
                )
                .unwrap(),
            )
            .unwrap();
        let data = |v| {
            store
                .lookup(Table::NfData, &nf_data_key(nft.as_bytes(), &id, v))
                .unwrap()
        };
        assert_eq!(
            data(10).as_deref().and_then(decode_nf_data),
            Some(Some(&[0x5c, 0x07, 7][..]))
        );
        assert_eq!(data(11).as_deref().and_then(decode_nf_data), Some(None));
        assert_eq!(
            store
                .lookup(Table::Schema, &[nft.as_bytes(), &hash.0.0[..]].concat())
                .unwrap(),
            Some(vec![0x5c, 0x07, 3])
        );
        assert_eq!(
            store
                .lookup(
                    Table::BlueprintType,
                    &blueprint_type_key(package.as_bytes(), "Shop", "Ticket")
                )
                .unwrap(),
            Some([&hash.0.0[..], &scrypto_encode(&ticket.1).unwrap()].concat())
        );
        assert_eq!(
            store.lookup(Table::NfDataType, nft.as_bytes()).unwrap(),
            Some(scrypto_encode(&data_type).unwrap())
        );
        assert_eq!(
            store.lookup(Table::NfIdType, nft.as_bytes()).unwrap(),
            Some(scrypto_encode(&NonFungibleIdType::Bytes).unwrap())
        );
    }

    /// A fungible vault's balance field holding `amount`, as the engine encodes it:
    /// `V1({ payload: V1(amount), lock_status: Unlocked })`.
    fn balance_field(amount: Decimal) -> Vec<u8> {
        let variant = |fields| ScryptoValue::Enum {
            discriminator: 0,
            fields,
        };
        let value = variant(vec![ScryptoValue::Tuple {
            fields: vec![
                variant(vec![ScryptoValue::Custom {
                    value: ScryptoCustomValue::Decimal(amount),
                }]),
                variant(vec![]),
            ],
        }]);
        scrypto_encode(&value).unwrap()
    }

    fn balance(
        vault: NodeId,
        change: radixd_ledger_types::SubstateChangeAction,
    ) -> LedgerTransactionReceipt {
        let mut r = empty_receipt();
        let mut fields = index_map_new();
        fields.insert(SubstateKey::Field(0), change);
        let mut parts = index_map_new();
        parts.insert(PartitionNumber(64), fields);
        r.state_changes
            .substate_level_changes
            .by_node_id
            .insert(vault, parts);
        r
    }

    #[test]
    fn every_balance_write_and_a_deletion_go_into_the_vault_s_history() {
        #![allow(clippy::unwrap_used, reason = "test")]
        use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let owner = node(EntityType::GlobalAccount, 1);
        let resource = node(EntityType::GlobalFungibleResourceManager, 2);
        let vault = node(EntityType::InternalFungibleVault, 3);
        let mut a = Ancestry::default();
        a.seed_vault(
            vault,
            radixd_ingest::Parent {
                node: owner,
                partition: PartitionNumber(64),
            },
            resource,
        );
        let five = balance_field(Decimal::from(5));
        let seven = balance_field(Decimal::from(7));
        let stretch = [
            (10, balance(vault, Create { new: five.clone() })),
            (
                11,
                balance(
                    vault,
                    Update {
                        new: seven.clone(),
                        previous: five,
                    },
                ),
            ),
            (12, balance(vault, Delete { previous: seven })),
        ];
        store
            .commit(&stretch_batch(&stretch, &mut a, Some(&store)).unwrap())
            .unwrap();
        let history = store
            .scan_prefix(Table::VaultHistory, vault.as_bytes())
            .unwrap();
        assert_eq!(
            history,
            vec![
                (
                    vault_history_key(vault.as_bytes(), 10),
                    attos(Decimal::from(5)).to_vec()
                ),
                (
                    vault_history_key(vault.as_bytes(), 11),
                    attos(Decimal::from(7)).to_vec()
                ),
                (vault_history_key(vault.as_bytes(), 12), Vec::new()),
            ]
        );
        assert_eq!(
            store.lookup(Table::VaultBalance, vault.as_bytes()),
            Ok(None)
        );
    }

    #[test]
    fn a_quiet_stretch_moves_the_cursor_and_writes_nothing_else() {
        let r = empty_receipt();
        let b = stretch_batch(&[(10, r.clone()), (11, r)], &mut Ancestry::default(), None).unwrap();
        assert_eq!((b.first(), b.last(), b.len()), (10, 11, 0));
    }
}
