//! Metadata entries, as the Gateway's `EntityMetadataProcessor` keeps them: each entry's state
//! after each write, a key's first sighting (the version of its first write, whatever it
//! wrote, and its place among that transaction's new keys), and each entity's count of entries
//! holding a value when it changes.

use radix_common::prelude::NodeId;
use radixd_index_store::{
    Batch, MINT_PLACE_UNKNOWN, Table, kv_entry_value, nf_mint_order_key, nf_mint_value,
    package_blueprint_touch_key, substate_key,
};
use radixd_ingest::{
    blueprint_touches, global_entities_created, metadata_writes, storage_order_place,
    substate_writes,
};
use radixd_ingest::{code_touches, original_codes};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::{IndexError, StretchState};

/// One transaction's writes to the substates entity details read, each kept with its version
/// (a deletion as an empty value).
/// With them, the blueprints and code hashes each package's pages move first (see
/// [`blueprint_touches`] and [`code_touches`]), and the original code written, once per hash.
///
/// # Errors
/// [`IndexError::Substate`] when an original code substate does not decode.
pub(super) fn index_substates(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
) -> Result<(), IndexError> {
    for write in substate_writes(receipt) {
        batch.put(
            Table::Substate,
            substate_key(write.node.as_bytes(), write.partition, &write.key, version),
            write.value.unwrap_or_default(),
        );
    }
    for (package, keys) in blueprint_touches(receipt) {
        for (place, key) in (0u32..).zip(keys) {
            batch.put(
                Table::PackageBlueprintTouch,
                package_blueprint_touch_key(package.as_bytes(), version, place),
                key,
            );
        }
    }
    for (package, touches) in code_touches(receipt) {
        for (place, touch) in (0u32..).zip(touches) {
            batch.put(
                Table::PackageCodeTouch,
                package_blueprint_touch_key(package.as_bytes(), version, place),
                [&touch.hash[..], &[u8::from(touch.deleted)]].concat(),
            );
        }
    }
    let codes = original_codes(receipt)
        .map_err(|_| IndexError::Substate(version, "an original code entry".into()))?;
    for (hash, code) in codes {
        batch.put(Table::PackageCode, hash.to_vec(), code);
    }
    Ok(())
}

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
            version.to_be_bytes().to_vec(),
        );
    }
    let mut deltas: Vec<(NodeId, i64)> = Vec::new();
    let mut place = 0u32;
    for write in metadata_writes(receipt).map_err(|e| IndexError::Changes(version, e))? {
        let entity_key = [write.entity.as_bytes(), &write.key[..]].concat();
        batch.put(
            Table::MetadataEntry,
            [&entity_key[..], &version.to_be_bytes()].concat(),
            kv_entry_value(write.value.as_deref(), write.locked),
        );
        // The Gateway adds a definition for any write to a key it has not seen.
        if !entries.key_known(&entries.meta_keys, Table::MetadataKey, &entity_key, version)? {
            batch.put(
                Table::MetadataKey,
                entity_key.clone(),
                nf_mint_value(version, place),
            );
            // The Gateway lists the keys one transaction defines by their storage hash (measured
            // on mainnet), not in the receipt's order.
            let hashed = storage_order_place(MINT_PLACE_UNKNOWN, MINT_PLACE_UNKNOWN, &write.key);
            batch.put(
                Table::MetadataKeyOrder,
                nf_mint_order_key(write.entity.as_bytes(), version, hashed, &write.key),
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
            [entity.as_bytes(), &version.to_be_bytes()[..]].concat(),
            after.to_be_bytes().to_vec(),
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "package_tests.rs"]
mod package_tests;
