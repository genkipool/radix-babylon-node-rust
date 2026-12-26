//! Each resource's supply totals when the node no longer keeps every receipt, so that its mints
//! and burns cannot be added up from genesis (see `totals_seed`, which does when it does).
//!
//! What a resource has now is still exact: between transactions every token is in a vault, so its
//! supply is the sum of them. So are the ids a non-fungible resource ever minted, which stay in
//! its data once burned, and with both, the ids it burned. Only a fungible resource's burns are
//! not told by the state: they are counted from the oldest receipt the node keeps, and what was
//! minted is the supply and those burns.

use std::collections::HashMap;

use radix_common::math::{CheckedSub, I192, U256};
use radix_common::prelude::{EntityType, NodeId};
use radixd_index_store::{
    Row, Rows, SUPPLY_KNOWN, Store, Table, decode_u64_value, decode_vault_balance, versioned_key,
};
use radixd_ingest::{ATTOS_PER_TOKEN, Supply, SupplyError};

use crate::SeedFailure;
use crate::chunked::{Chunked, pieces};
use crate::rules::SeedError;

/// What each fungible resource burned in the receipts the node keeps, in attos.
pub type Burned = HashMap<NodeId, U256>;

/// Writes every resource's totals at `tip`, and last the [`SUPPLY_KNOWN`] mark. How many
/// resources have totals.
pub(crate) fn seed_supply(store: &Store, tip: u64, burned: &Burned) -> Result<u64, SeedFailure> {
    let supplies = supply_from_state(store, burned)?;
    let mut out = Chunked::new(store);
    for (resource, supply) in &supplies {
        out.push((
            Table::ResourceSupply,
            versioned_key(resource.as_bytes(), tip),
            supply.to_bytes().to_vec(),
        ))?;
    }
    // The mark last: a seed cut short before it leaves no totals to read.
    out.push((Table::Checkpoint, SUPPLY_KNOWN.to_vec(), Vec::new()))?;
    out.flush()?;
    Ok(supplies.len() as u64)
}

/// The totals of every resource some of which was minted, as `store`'s newest rows and `burned`
/// tell them.
///
/// # Errors
/// The store's; [`SeedError::Holder`] for a vault whose rows do not tell what it holds, or a
/// resource whose count of minted ids does not read; [`SeedError::Supply`] (at version 0) for
/// totals no ledger holds.
pub fn supply_from_state(
    store: &Store,
    burned: &Burned,
) -> Result<HashMap<NodeId, Supply>, SeedFailure> {
    let refused = |e| SeedError::Supply(0, e);
    let mut supplies = in_vaults(store)?;
    for (resource, attos) in burned {
        let burns = Supply {
            minted: *attos,
            burned: *attos,
        };
        let supply = supplies.entry(*resource).or_default();
        *supply = supply.checked_add(burns).map_err(refused)?;
    }
    // The ids tell a non-fungible resource's totals whole.
    let kind = [EntityType::GlobalNonFungibleResourceManager as u8];
    let mut minted = store.seeker(Table::NfMintOrder);
    for (key, _) in store.scan_prefix(Table::GlobalEntity, &kind)? {
        let resource = node(&key)?;
        let last = minted.last_versioned(resource.as_bytes(), u64::MAX)?;
        let ids = last.map_or(Some(0), |(_, count)| decode_u64_value(&count));
        let minted = U256::from(ids.ok_or(SeedError::Holder(resource))?) * ATTOS_PER_TOKEN;
        let held = supplies.remove(&resource).unwrap_or_default();
        let burned = minted
            .checked_sub(held.minted)
            .ok_or_else(|| refused(SupplyError::BurnedMoreThanMinted(resource)))?;
        supplies.insert(resource, Supply { minted, burned });
    }
    supplies.retain(|_, supply| supply.minted != U256::ZERO);
    Ok(supplies)
}

/// What all the vaults of each resource hold, those of royalties too, as if minted and never
/// burned. Both tables go by vault, so they are read side by side.
fn in_vaults(store: &Store) -> Result<HashMap<NodeId, Supply>, SeedFailure> {
    let mut sums: HashMap<NodeId, Supply> = HashMap::new();
    let mut resources = each_row(store, Table::VaultResource);
    for row in each_row(store, Table::VaultBalance) {
        let (key, balance) = row?;
        let vault = node(&key)?;
        let resource = loop {
            match resources.next().transpose()? {
                Some((of, resource)) if of == key => break node(&resource)?,
                // A vault that is gone.
                Some((of, _)) if of < key => {}
                _ => return Err(SeedError::Holder(vault).into()),
            }
        };
        let minted = decode_vault_balance(&balance)
            .and_then(|(attos, _)| U256::try_from(I192::from_le_bytes(&attos)).ok())
            .ok_or(SeedError::Holder(vault))?;
        let held = Supply {
            minted,
            burned: U256::ZERO,
        };
        let sum = sums.entry(resource).or_default();
        *sum = sum.checked_add(held).map_err(|e| SeedError::Supply(0, e))?;
    }
    Ok(sums)
}

/// Every row of `table` in key order, a piece of them in memory at a time.
fn each_row(store: &Store, table: Table) -> impl Iterator<Item = Result<Row, SeedFailure>> {
    pieces(store, table).flat_map(|piece| {
        let (rows, failed) = match piece {
            Ok(rows) => (rows, None),
            Err(e) => (Vec::new(), Some(Err(e))),
        };
        rows.into_iter().map(Ok).chain(failed)
    })
}

fn node(bytes: &[u8]) -> Result<NodeId, SeedError> {
    let node = bytes.try_into().map(NodeId);
    node.map_err(|_| SeedError::BadSubstateKey(bytes.to_vec()))
}

#[cfg(test)]
#[path = "supply_seed_tests.rs"]
mod tests;
