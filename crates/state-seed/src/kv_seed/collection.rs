//! The map collections the seed reads and dates, and how a receipt writes to each.

use radixd_index_store::node_entry_key;
use radixd_indexer::{
    AUTHORIZED_DEPOSITORS_MAP, KV_MAP, METADATA_MAP, MapTables, RESOURCE_PREFERENCES_MAP,
};
use radixd_ingest::{
    AUTHORIZED_DEPOSITORS_PARTITION, ChangeError, MapWrite, RESOURCE_PREFERENCES_PARTITION,
    account_rule_writes, kv_writes, metadata_writes,
};
use radixd_ledger_types::LedgerTransactionReceipt;

/// A map collection the seed reads and dates: its partition, its tables and how a receipt
/// writes to it.
#[derive(Debug)]
pub(super) struct Collection {
    /// Its partition and tables; the key table is seeded provisionally (leaf version, unknown
    /// place, and entry) until dating corrects it.
    pub(super) tables: MapTables,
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
    tables: KV_MAP,
    writes: kv_receipt_writes,
    metadata_rules: false,
};

/// Global entities' metadata entries.
pub(super) const METADATA: Collection = Collection {
    tables: METADATA_MAP,
    writes: metadata_receipt_writes,
    metadata_rules: true,
};

/// Accounts' resource preferences.
pub(super) const RESOURCE_PREFERENCES: Collection = Collection {
    tables: RESOURCE_PREFERENCES_MAP,
    writes: preference_receipt_writes,
    metadata_rules: false,
};

/// Accounts' authorized depositors.
pub(super) const AUTHORIZED_DEPOSITORS: Collection = Collection {
    tables: AUTHORIZED_DEPOSITORS_MAP,
    writes: depositor_receipt_writes,
    metadata_rules: false,
};

pub(super) fn kv_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    Ok(keyed(kv_writes(r)?))
}

pub(super) fn metadata_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    Ok(keyed(metadata_writes(r)?))
}

/// Each write's row key (node, then entry) and whether it created the entry.
fn keyed(writes: Vec<MapWrite>) -> Vec<(Vec<u8>, bool)> {
    writes
        .into_iter()
        .map(|w| (node_entry_key(w.node.as_bytes(), &w.key), w.created))
        .collect()
}

/// One partition's writes to accounts' rules, each as a "creation" (see the module's notes).
fn rule_writes(r: &LedgerTransactionReceipt, partition: u8) -> Writes {
    Ok(account_rule_writes(r)?
        .into_iter()
        .filter(|w| w.partition == partition)
        .map(|w| (node_entry_key(w.node.as_bytes(), &w.key), true))
        .collect())
}

pub(super) fn preference_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    rule_writes(r, RESOURCE_PREFERENCES_PARTITION)
}

pub(super) fn depositor_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    rule_writes(r, AUTHORIZED_DEPOSITORS_PARTITION)
}
