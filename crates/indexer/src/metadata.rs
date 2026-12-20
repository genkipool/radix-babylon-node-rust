//! Metadata entries, as the Gateway's `EntityMetadataProcessor` keeps them: each entry's state
//! after each write, a key's first sighting (the version of its first write, whatever it
//! wrote, and its place among that transaction's new keys), and each entity's count of entries
//! holding a value when it changes.

use radix_common::prelude::NodeId;
use radixd_index_store::{
    Batch, PLACE_UNKNOWN, Table, first_seen_order_key, first_seen_value, kv_entry_value,
    map_entry_key, u64_value, versioned_key,
};
use radixd_ingest::{global_entities_created, metadata_writes, storage_order_place};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::{IndexError, StretchState};

/// One transaction's metadata writes, and the global entities it created.
pub(super) fn index_metadata(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    for entity in global_entities_created(receipt) {
        batch.put(
            Table::GlobalEntity,
            entity.as_bytes().to_vec(),
            u64_value(version),
        );
    }
    let mut deltas: Vec<(NodeId, i64)> = Vec::new();
    let mut place = 0u32;
    for write in metadata_writes(receipt).map_err(|e| IndexError::Changes(version, e))? {
        let entity_key = [write.entity.as_bytes(), &write.key[..]].concat();
        batch.put(
            Table::MetadataEntry,
            map_entry_key(write.entity.as_bytes(), &write.key, version),
            kv_entry_value(write.value.as_deref(), write.locked),
        );
        // The Gateway adds a definition for any write to a key it has not seen.
        if !entries.key_known(&entries.meta_keys, Table::MetadataKey, &entity_key, version)? {
            batch.put(
                Table::MetadataKey,
                entity_key.clone(),
                first_seen_value(version, place),
            );
            // The Gateway lists the keys one transaction defines by their storage hash (measured
            // on mainnet), not in the receipt's order.
            let hashed = storage_order_place(PLACE_UNKNOWN, PLACE_UNKNOWN, &write.key);
            batch.put(
                Table::MetadataKeyOrder,
                first_seen_order_key(write.entity.as_bytes(), version, hashed, &write.key),
                Vec::new(),
            );
            entries.meta_keys.insert(entity_key);
            place += 1;
        }
        if write.delta != 0 {
            match deltas.iter_mut().find(|(e, _)| *e == write.entity) {
                Some((_, d)) => *d += i64::from(write.delta),
                None => deltas.push((write.entity, i64::from(write.delta))),
            }
        }
    }
    for (entity, delta) in deltas {
        if delta == 0 {
            continue;
        }
        let before = entries.count(&entries.meta_counts, Table::MetadataCount, &entity, version)?;
        let after = before.checked_add_signed(delta).ok_or_else(|| {
            IndexError::Store(version, format!("{entity:?}: metadata count below zero"))
        })?;
        entries.meta_counts.insert(entity, after);
        batch.put(
            Table::MetadataCount,
            versioned_key(entity.as_bytes(), version),
            u64_value(after),
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
pub(crate) mod tests;
