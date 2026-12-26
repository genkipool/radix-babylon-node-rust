//! Each resource's supply totals: a `resource_supply` row at every transaction that mints or
//! burns it, as the Gateway's `resource_entity_supply_history`.

use super::*;
use radixd_index_store::Rows;

impl StretchState<'_> {
    /// A resource's totals before the next change: this stretch's, or its last row's (none:
    /// nothing minted or burned yet).
    fn supply(&self, resource: &NodeId, version: u64) -> Result<Supply, IndexError> {
        if let Some(supply) = self.supplies.get(resource) {
            return Ok(*supply);
        }
        match self
            .store
            .last_versioned(Table::ResourceSupply, resource.as_bytes(), u64::MAX)
            .map_err(bad(version))?
        {
            Some((_, value)) => Supply::from_bytes(&value).ok_or_else(|| {
                IndexError::Store(
                    version,
                    format!("malformed {:?} row", Table::ResourceSupply),
                )
            }),
            None => Ok(Supply::default()),
        }
    }
}

/// Whether a stretch from `first` writes the rows that need the whole ledger and that `mark`
/// (`SUPPLY_FROM_GENESIS`, `BADGES_FROM_GENESIS`) tells of: the index already holds them from
/// genesis, or the stretch starts at the first transaction (then `batch` sets the mark; a store
/// commits it only on an index with nothing past version 0).
pub(super) fn known(
    store: &Store,
    batch: &mut Batch,
    first: u64,
    mark: &[u8],
) -> Result<bool, IndexError> {
    let marked = store
        .lookup(Table::Checkpoint, mark)
        .map_err(bad(first))?
        .is_some();
    if marked {
        return Ok(true);
    }
    if first == 1 {
        batch.put(Table::Checkpoint, mark.to_vec(), Vec::new());
    }
    Ok(first == 1)
}

/// The supply rows of one transaction (none unless the index holds totals from genesis).
pub(super) fn index_supply(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    if !entries.supply_known {
        return Ok(());
    }
    let refused = |e| IndexError::Supply(version, e);
    for (resource, change) in radixd_ingest::supply_changes(receipt).map_err(refused)? {
        let after = entries
            .supply(&resource, version)?
            .checked_add(change)
            .map_err(refused)?;
        if after.total().is_none() {
            return Err(refused(SupplyError::BurnedMoreThanMinted(resource)));
        }
        entries.supplies.insert(resource, after);
        batch.put(
            Table::ResourceSupply,
            versioned_key(resource.as_bytes(), version),
            after.to_bytes().to_vec(),
        );
    }
    Ok(())
}
