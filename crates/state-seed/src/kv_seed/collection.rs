//! The map collections the seed reads and dates, and how a receipt writes to each.

use radixd_index_store::Table;
use radixd_ingest::{
    AUTHORIZED_DEPOSITORS_PARTITION, ChangeError, KV_ENTRIES_PARTITION, METADATA_PARTITION,
    RESOURCE_PREFERENCES_PARTITION, account_rule_writes, kv_writes, metadata_writes,
};
use radixd_ledger_types::LedgerTransactionReceipt;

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

pub(super) fn kv_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    Ok(kv_writes(r)?
        .into_iter()
        .map(|w| ([w.store.as_bytes(), &w.key[..]].concat(), w.created))
        .collect())
}

pub(super) fn metadata_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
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

pub(super) fn preference_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    rule_writes(r, RESOURCE_PREFERENCES_PARTITION)
}

pub(super) fn depositor_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    rule_writes(r, AUTHORIZED_DEPOSITORS_PARTITION)
}
