//! Metadata entries, as the Gateway's `EntityMetadataProcessor` keeps them: each entry's state
//! after each write, a key's first sighting (the version of its first write, whatever it
//! wrote, and its place among that transaction's new keys), and each entity's count of entries
//! holding a value when it changes.

use radixd_index_store::{Batch, Table, u64_value};
use radixd_ingest::{global_entities_created, metadata_writes};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::maps::{KeyRule, index_map_writes};
use super::{IndexError, StretchState};

/// One transaction's metadata writes, and the global entities it created.
pub(super) fn index_metadata(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    for entity in global_entities_created(receipt) {
        entries.holders.created(entity, version);
        batch.put(
            Table::GlobalEntity,
            entity.as_bytes().to_vec(),
            u64_value(version),
        );
    }
    let writes = metadata_writes(receipt).map_err(|e| IndexError::Changes(version, e))?;
    index_map_writes(batch, version, KeyRule::Metadata, &writes, entries)
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
pub(crate) mod tests;
