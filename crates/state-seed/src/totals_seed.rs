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
//!
//! The same pass writes the epochs each validator was active in (see [`Uptimes`]), which a
//! pruned node gives from the oldest epoch it keeps.

use std::collections::HashMap;

use radix_common::prelude::NodeId;
use radixd_index_store::{SUPPLY_FROM_GENESIS, Store, Table, versioned_key};
use radixd_ingest::{Emission, Supply, supply_changes, validator_emissions};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::SeedError;
use crate::uptime_seed::Uptimes;
use crate::{SeedFailure, decode_stored};

/// What the pass over every receipt did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TotalsSeed {
    /// Receipts read, newest first from the tip.
    pub receipts_read: u64,
    /// Resources minted or burned at least once: one row each (none when not from genesis).
    pub resources: u64,
    /// Every receipt down to genesis was there: the supply rows and mark were written.
    pub from_genesis: bool,
    /// Validators' epoch rows.
    pub uptime_rows: u64,
}

/// What one receipt mints and burns, and the emissions it tells.
pub(crate) struct Moved {
    supply: Vec<(NodeId, Supply)>,
    emissions: Vec<Emission>,
}

impl Moved {
    /// `None` for a receipt that does none of it.
    pub(crate) fn by(
        receipt: &LedgerTransactionReceipt,
        version: u64,
    ) -> Result<Option<Self>, SeedFailure> {
        let supply = supply_changes(receipt).map_err(|e| SeedError::Supply(version, e))?;
        let emissions = validator_emissions(receipt).map_err(|v| SeedError::Uptime(version, v))?;
        let some = !supply.is_empty() || !emissions.is_empty();
        Ok(some.then(|| Self {
            supply: supply.into_iter().collect(),
            emissions,
        }))
    }
}

/// The totals being added up, from the newest receipt down.
pub(crate) struct Totals<'s> {
    store: &'s Store,
    /// Each resource's totals and the version of its last change (the first one seen).
    supply: HashMap<NodeId, (Supply, u64)>,
    uptimes: Uptimes<'s>,
}

impl<'s> Totals<'s> {
    /// None yet; what a seed cut short may have left stood at another tip, and is removed.
    pub(crate) fn start(store: &'s Store) -> Result<Self, SeedFailure> {
        store.seed_delete(&[(Table::Checkpoint, SUPPLY_FROM_GENESIS.to_vec())])?;
        store.seed_clear(Table::ResourceSupply, &[])?;
        Ok(Self {
            store,
            supply: HashMap::new(),
            uptimes: Uptimes::start(store)?,
        })
    }

    pub(crate) fn add(&mut self, version: u64, moved: Moved) -> Result<(), SeedFailure> {
        self.uptimes.add(&moved.emissions)?;
        for (resource, change) in moved.supply {
            let (supply, _) = self
                .supply
                .entry(resource)
                .or_insert((Supply::default(), version));
            *supply = supply
                .checked_add(change)
                .map_err(|e| SeedError::Supply(version, e))?;
        }
        Ok(())
    }

    /// Writes the rows, after `receipts_read` receipts down from `tip`: the supply's only when
    /// they reach genesis.
    pub(crate) fn finish(self, tip: u64, receipts_read: u64) -> Result<TotalsSeed, SeedFailure> {
        let from_genesis = receipts_read == tip;
        let uptime_rows = self.uptimes.finish(from_genesis)?;
        if !from_genesis {
            return Ok(TotalsSeed {
                receipts_read,
                uptime_rows,
                ..TotalsSeed::default()
            });
        }
        let mut out = Chunked::new(self.store);
        for (resource, (supply, version)) in &self.supply {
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
        Ok(TotalsSeed {
            receipts_read,
            resources: self.supply.len() as u64,
            from_genesis,
            uptime_rows,
        })
    }
}

/// The totals alone, for a `store` whose other rows are in: reads every receipt from `tip` down to
/// version 1, decoding them in `threads` threads, and writes each resource's totals and the
/// [`SUPPLY_FROM_GENESIS`] mark, which are left out when a receipt is missing (a pruned node), and
/// the validators' epochs. Rows and marks a seed cut short left are removed first.
///
/// # Errors
/// The node's or the store's; [`SeedError::Receipt`] for a receipt that does not decode,
/// [`SeedError::Supply`] or [`SeedError::Uptime`] for a mint, burn or emission event that does
/// not, or totals no ledger holds.
pub fn seed_totals(
    node: &NodeDb,
    store: &Store,
    tip: u64,
    threads: usize,
) -> Result<TotalsSeed, SeedFailure> {
    let mut totals = Totals::start(store)?;
    let read = node.receipts().back_parallel(
        tip.saturating_add(1),
        tip,
        threads,
        |version, bytes| Moved::by(&decode_stored(version, bytes)?, version),
        |version, moved| {
            totals.add(version, moved)?;
            Ok(false)
        },
    )?;
    totals.finish(tip, read)
}
