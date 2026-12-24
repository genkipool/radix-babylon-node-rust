//! Keyed map collections (key-value stores, metadata, accounts' resource preferences and
//! authorized depositors): the tables each one keeps, and the one writer key-value stores and
//! metadata share. Writers, the seed and the API all read the table sets from here.

use std::collections::{HashMap, HashSet};

use radix_common::prelude::NodeId;
use radixd_index_store::{
    Batch, PLACE_UNKNOWN, Table, first_seen_order_key, first_seen_value, kv_entry_value,
    map_entry_key, node_entry_key, u64_value, versioned_key,
};
use radixd_ingest::{
    AUTHORIZED_DEPOSITORS_PARTITION, KV_ENTRIES_PARTITION, METADATA_PARTITION, MapWrite,
    RESOURCE_PREFERENCES_PARTITION, storage_order_place,
};

use super::{IndexError, StretchState};

/// The tables of one map collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapTables {
    /// The collection's partition.
    pub partition: u8,
    /// node ‖ key → its first sighting (key-value stores, metadata) or its last write
    /// (accounts' rules): version and place.
    pub key: Table,
    /// node ‖ version ‖ place ‖ key → nothing: the keys in the order the API lists them.
    pub order: Table,
    /// node ‖ key ‖ version → the entry after that write.
    pub entry: Table,
    /// node ‖ version → its count of entries holding a value (none for accounts' rules).
    pub count: Option<Table>,
}

/// Key-value stores' entries.
pub const KV_MAP: MapTables = MapTables {
    partition: KV_ENTRIES_PARTITION,
    key: Table::KvKey,
    order: Table::KvKeyOrder,
    entry: Table::KvEntry,
    count: Some(Table::KvCount),
};

/// Global entities' metadata entries.
pub const METADATA_MAP: MapTables = MapTables {
    partition: METADATA_PARTITION,
    key: Table::MetadataKey,
    order: Table::MetadataKeyOrder,
    entry: Table::MetadataEntry,
    count: Some(Table::MetadataCount),
};

/// Accounts' resource preferences.
pub const RESOURCE_PREFERENCES_MAP: MapTables = MapTables {
    partition: RESOURCE_PREFERENCES_PARTITION,
    key: Table::ResourcePreference,
    order: Table::ResourcePreferenceOrder,
    entry: Table::ResourcePreferenceEntry,
    count: None,
};

/// Accounts' authorized depositors.
pub const AUTHORIZED_DEPOSITORS_MAP: MapTables = MapTables {
    partition: AUTHORIZED_DEPOSITORS_PARTITION,
    key: Table::AuthorizedDepositor,
    order: Table::AuthorizedDepositorOrder,
    entry: Table::AuthorizedDepositorEntry,
    count: None,
};

/// The tables of an account's rules collection: [`AUTHORIZED_DEPOSITORS_MAP`] for its
/// partition, else [`RESOURCE_PREFERENCES_MAP`].
#[must_use]
pub const fn account_rules_map(partition: u8) -> &'static MapTables {
    if partition == AUTHORIZED_DEPOSITORS_PARTITION {
        &AUTHORIZED_DEPOSITORS_MAP
    } else {
        &RESOURCE_PREFERENCES_MAP
    }
}

/// What this stretch learned of one counted collection so far, read before the store.
#[derive(Debug, Default)]
pub(super) struct MapState {
    /// Keys (node ‖ key) first seen in this stretch.
    keys: HashSet<Vec<u8>>,
    /// Each node's count of entries holding a value, after this stretch so far.
    counts: HashMap<NodeId, u64>,
}

/// How a counted collection dates and orders its keys, as the Gateway does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeyRule {
    /// Key-value stores: a key is first seen at a write that creates its substate, and one
    /// transaction's new keys are listed in the receipt's order.
    Kv,
    /// Metadata: a key is first seen at any write to it, and one transaction's new keys are
    /// listed by their storage hash (measured on mainnet).
    Metadata,
}

impl KeyRule {
    pub(super) const fn tables(self) -> &'static MapTables {
        match self {
            Self::Kv => &KV_MAP,
            Self::Metadata => &METADATA_MAP,
        }
    }

    /// The table of each node's count of entries holding a value: both rules' collections are
    /// counted.
    pub(super) const fn count_table(self) -> Table {
        match self {
            Self::Kv => Table::KvCount,
            Self::Metadata => Table::MetadataCount,
        }
    }
}

/// One transaction's writes to a counted collection: each entry's new state, a key's first
/// sighting and place, and each node's count of entries holding a value when it changes.
pub(super) fn index_map_writes(
    batch: &mut Batch,
    version: u64,
    rule: KeyRule,
    writes: &[MapWrite],
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    let of = rule.tables();
    let mut deltas: Vec<(NodeId, i64)> = Vec::new();
    let mut place = 0u32;
    for write in writes {
        let node = write.node.as_bytes();
        let node_key = node_entry_key(node, &write.key);
        batch.put(
            of.entry,
            map_entry_key(node, &write.key, version),
            kv_entry_value(write.value.as_deref(), write.locked),
        );
        let sighting = rule == KeyRule::Metadata || write.created;
        if sighting && !entries.key_known(&entries.map(rule).keys, of.key, &node_key, version)? {
            batch.put(of.key, node_key.clone(), first_seen_value(version, place));
            let order_place = match rule {
                KeyRule::Kv => place,
                KeyRule::Metadata => storage_order_place(PLACE_UNKNOWN, PLACE_UNKNOWN, &write.key),
            };
            batch.put(
                of.order,
                first_seen_order_key(node, version, order_place, &write.key),
                Vec::new(),
            );
            entries.map_mut(rule).keys.insert(node_key);
            place += 1;
        }
        if write.delta != 0 {
            match deltas.iter_mut().find(|(n, _)| *n == write.node) {
                Some((_, d)) => *d += i64::from(write.delta),
                None => deltas.push((write.node, i64::from(write.delta))),
            }
        }
    }
    let count_table = rule.count_table();
    for (node, delta) in deltas {
        if delta == 0 {
            continue;
        }
        let before = entries.count(&entries.map(rule).counts, count_table, &node, version)?;
        let after = before.checked_add_signed(delta).ok_or_else(|| {
            IndexError::Store(version, format!("{node:?}: {count_table:?} below zero"))
        })?;
        entries.map_mut(rule).counts.insert(node, after);
        batch.put(
            count_table,
            versioned_key(node.as_bytes(), version),
            u64_value(after),
        );
    }
    Ok(())
}
