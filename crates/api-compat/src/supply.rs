//! A resource's supply totals as the Gateway's entity details give them (`total_supply`,
//! `total_minted`, `total_burned`), read from the `resource_supply` rows the indexer keeps from
//! genesis (see `radixd_ingest::supply_changes`).

use radix_common::prelude::NodeId;
use radixd_index_store::{SUPPLY_FROM_GENESIS, Store, Table};
use radixd_ingest::{Supply, token_string};
use serde_json::{Value, json};

use crate::nf_data::DataError;

/// The resource's totals at `at`: its last row at or before it, nothing minted or burned when
/// it has none. `None` when the index does not hold totals from genesis.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn supply_at(
    store: &Store,
    resource: &NodeId,
    at: u64,
) -> Result<Option<Supply>, DataError> {
    if store
        .lookup(Table::Checkpoint, SUPPLY_FROM_GENESIS)?
        .is_none()
    {
        return Ok(None);
    }
    let probe = [resource.as_bytes(), &at.to_be_bytes()[..]].concat();
    match store.last_at_or_before(Table::ResourceSupply, &probe)? {
        Some((key, value)) if key.starts_with(resource.as_bytes()) => Supply::from_bytes(&value)
            .map(Some)
            .ok_or(DataError::Malformed),
        _ => Ok(Some(Supply::default())),
    }
}

/// Sets the three totals on a resource's details.
///
/// # Errors
/// [`DataError::Malformed`] when more was burned than minted.
pub(crate) fn put_supply(details: &mut Value, supply: Supply) -> Result<(), DataError> {
    let total = supply.total().ok_or(DataError::Malformed)?;
    details["total_supply"] = json!(token_string(total));
    details["total_minted"] = json!(token_string(supply.minted));
    details["total_burned"] = json!(token_string(supply.burned));
    Ok(())
}

#[cfg(test)]
#[path = "supply_tests.rs"]
mod tests;
