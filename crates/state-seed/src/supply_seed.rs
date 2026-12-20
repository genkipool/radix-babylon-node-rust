//! Each resource's supply totals at the seed's tip, summed from the mint and burn events of
//! every receipt back to genesis (see `radixd_ingest::supply_changes`). The node's state holds
//! a resource's total supply but not what was minted and burned, which the Gateway lists, and a
//! total from part of the ledger would be wrong: a node that no longer keeps every receipt gets
//! no rows and no [`SUPPLY_FROM_GENESIS`] mark, and entity details keep reading the supply
//! from the resource's state.
//!
//! One row per resource, at the version of its last mint or burn: the follower carries the
//! totals on from there (`radixd_indexer`'s `resource_supply` rows), and a read at or after
//! the seed's tip finds that row.

use std::collections::HashMap;

use radix_common::prelude::NodeId;
use radixd_index_store::{SUPPLY_FROM_GENESIS, Store, Table, versioned_key};
use radixd_ingest::{Supply, supply_changes};

use crate::SeedFailure;
use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::SeedError;

/// What the supply pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SupplySeed {
    /// Receipts read, newest first from the tip.
    pub receipts_read: u64,
    /// Resources minted or burned at least once: one row each (none when not from genesis).
    pub resources: u64,
    /// Every receipt down to genesis was there: the rows and the mark were written.
    pub from_genesis: bool,
}

/// Reads every receipt from `tip` down to version 1, decoding them in `threads` threads, and
/// writes each resource's totals and the [`SUPPLY_FROM_GENESIS`] mark; writes nothing when a
/// receipt is missing (a pruned node). Rows and mark a seed cut short left are removed first.
///
/// # Errors
/// The node's or the store's; [`SeedError::Receipt`] for a receipt that does not decode,
/// [`SeedError::Supply`] for a mint or burn event that does not, or totals no ledger holds.
pub fn seed_supply(
    node: &NodeDb,
    store: &Store,
    tip: u64,
    threads: usize,
) -> Result<SupplySeed, SeedFailure> {
    // What a seed cut short may have left: its totals stood at another tip.
    store.seed_delete(&[(Table::Checkpoint, SUPPLY_FROM_GENESIS.to_vec())])?;
    store.seed_clear(Table::ResourceSupply, &[])?;
    // Each resource's totals and the version of its last change (the first one seen).
    let mut totals: HashMap<NodeId, (Supply, u64)> = HashMap::new();
    let receipts_read = node.receipts().back_parallel(
        tip.saturating_add(1),
        tip,
        threads,
        |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedError::Receipt(format!("{version}: {e:?}")))?;
            let changes = supply_changes(&receipt).map_err(|e| SeedError::Supply(version, e))?;
            Ok((!changes.is_empty()).then_some(changes))
        },
        |version, changes| {
            for (resource, change) in changes {
                let (supply, _) = totals
                    .entry(resource)
                    .or_insert((Supply::default(), version));
                *supply = supply
                    .checked_add(change)
                    .map_err(|e| SeedError::Supply(version, e))?;
            }
            Ok(false)
        },
    )?;
    let from_genesis = receipts_read == tip;
    if !from_genesis {
        return Ok(SupplySeed {
            receipts_read,
            ..SupplySeed::default()
        });
    }
    let mut out = Chunked::new(store);
    for (resource, (supply, version)) in &totals {
        if supply.total().is_none() {
            return Err(SeedError::Supply(
                *version,
                radixd_ingest::SupplyError::BurnedMoreThanMinted(*resource),
            )
            .into());
        }
        out.push((
            Table::ResourceSupply,
            versioned_key(resource.as_bytes(), *version),
            supply.to_bytes().to_vec(),
        ))?;
    }
    // The mark last: a seed cut short before it leaves no totals to read.
    out.push((Table::Checkpoint, SUPPLY_FROM_GENESIS.to_vec(), Vec::new()))?;
    out.flush()?;
    Ok(SupplySeed {
        receipts_read,
        resources: totals.len() as u64,
        from_genesis,
    })
}
