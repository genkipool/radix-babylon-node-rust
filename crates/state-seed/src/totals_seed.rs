//! Each resource's supply totals at the seed's tip, summed from the mint and burn events of
//! every receipt back to genesis (see `radixd_ingest::supply_changes`). The node's state does not
//! hold what was minted and burned, which the Gateway lists, and a total from part of the ledger
//! would be wrong: of a node that no longer keeps every receipt only the burns are kept here, and
//! the totals come from its state (see `supply_seed`).
//!
//! One row per resource, at the version of its last mint or burn: the follower carries the
//! totals on from there (`radixd_indexer`'s `resource_supply` rows), and a read at or after
//! the seed's tip finds that row.
//!
//! The same pass writes the epochs each validator was active in (see [`Uptimes`]), which a
//! pruned node gives from the oldest epoch it keeps; and who first asked for each badge and what
//! each implicit one stands for (see [`Badges`]), which it does not give; and when each id
//! first entered each vault (see [`VaultEntries`]), as far as the receipts tell.

use std::collections::HashMap;

use radix_common::math::U256;
use radix_common::prelude::NodeId;
use radixd_index_store::{SUPPLY_KNOWN, Store, Table, versioned_key};
use radixd_ingest::{Emission, Supply, supply_changes, validator_emissions};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::badges_seed::{BadgeReader, BadgeReads, Badges, Known};
use crate::chunked::Chunked;
use crate::node_db::{NodeDb, Receipts};
use crate::rules::{SeedError, SeedRow};
use crate::supply_seed::{Burned, seed_supply};
use crate::uptime_seed::Uptimes;
use crate::vault_ids_seed::{VaultEntries, id_entries};
use crate::{SeedFailure, decode_stored};

/// What the pass over every receipt did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TotalsSeed {
    /// Receipts read, newest first from the tip.
    pub receipts_read: u64,
    /// Resources minted at least once: one row each.
    pub resources: u64,
    /// Every receipt down to genesis was there: the supply rows are the sums of all of them.
    pub from_genesis: bool,
    /// Validators' epoch rows.
    pub uptime_rows: u64,
    /// Badges entities' access rules ask for, once for each entity (none when not from genesis).
    pub role_badges: u64,
    /// Implicit badges told what they stand for (none unless every raw transaction was there too).
    pub implicit_badges: u64,
    /// Ids vaults hold whose first entry a receipt told (the others keep their leaf's version).
    pub vault_ids: u64,
    /// Ids that entered a vault and left it, with their first entry.
    pub left_vault_ids: u64,
}

/// What one receipt mints and burns, the emissions it tells and the badges it makes known.
pub(crate) struct Moved {
    supply: Vec<(NodeId, Supply)>,
    emissions: Vec<Emission>,
    badges: Known,
    vault_ids: Vec<SeedRow>,
}

/// One thread's reader of what each receipt adds to the totals.
pub(crate) struct Reader<'n>(BadgeReader<'n>);

impl Reader<'_> {
    /// `None` for a receipt that adds nothing.
    pub(crate) fn read(
        &mut self,
        receipt: &LedgerTransactionReceipt,
        version: u64,
    ) -> Result<Option<Moved>, SeedFailure> {
        let supply = supply_changes(receipt).map_err(|e| SeedError::Supply(version, e))?;
        let emissions = validator_emissions(receipt).map_err(|v| SeedError::Uptime(version, v))?;
        let badges = self.0.read(receipt, version)?;
        let vault_ids = id_entries(receipt, version)?;
        let some = !supply.is_empty()
            || !emissions.is_empty()
            || !badges.is_nothing()
            || !vault_ids.is_empty();
        Ok(some.then(|| Moved {
            supply: supply.into_iter().collect(),
            emissions,
            badges,
            vault_ids,
        }))
    }
}

/// The totals being added up, from the newest receipt down.
pub(crate) struct Totals<'s> {
    store: &'s Store,
    /// Each resource's totals and the version of its last change (the first one seen).
    supply: HashMap<NodeId, (Supply, u64)>,
    uptimes: Uptimes<'s>,
    badges: Badges<'s>,
    vault_ids: VaultEntries<'s>,
}

/// What a pass has to read for the totals.
#[derive(Clone, Copy)]
pub(crate) struct Reads(BadgeReads);

impl Reads {
    /// A thread's reader over `receipts`.
    pub(crate) fn reader(self, receipts: Receipts<'_>) -> Reader<'_> {
        Reader(self.0.reader(receipts))
    }
}

impl<'s> Totals<'s> {
    /// None yet; what a seed cut short may have left stood at another tip, and is removed.
    pub(crate) fn start(node: &NodeDb, store: &'s Store) -> Result<Self, SeedFailure> {
        store.seed_delete(&[(Table::Checkpoint, SUPPLY_KNOWN.to_vec())])?;
        store.seed_clear(Table::ResourceSupply, &[])?;
        Ok(Self {
            store,
            supply: HashMap::new(),
            uptimes: Uptimes::start(store)?,
            badges: Badges::start(node, store)?,
            vault_ids: VaultEntries::start(store)?,
        })
    }

    pub(crate) const fn reads(&self) -> Reads {
        Reads(self.badges.reads)
    }

    pub(crate) fn add(&mut self, version: u64, moved: Moved) -> Result<(), SeedFailure> {
        self.uptimes.add(&moved.emissions)?;
        self.badges.add(moved.badges)?;
        self.vault_ids.add(moved.vault_ids)?;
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

    /// Writes the rows, after `receipts_read` receipts down from `tip`. When they do not reach
    /// genesis the supply's are left to [`seed_supply`], which needs what they say was burned.
    pub(crate) fn finish(
        self,
        tip: u64,
        receipts_read: u64,
    ) -> Result<(TotalsSeed, Option<Burned>), SeedFailure> {
        let from_genesis = receipts_read == tip;
        let uptime_rows = self.uptimes.finish(from_genesis)?;
        let (role_badges, implicit_badges) = self.badges.finish(from_genesis)?;
        let ids = self.vault_ids.finish()?;
        if !from_genesis {
            let fungible = self.supply.into_iter().filter(|(resource, (supply, _))| {
                resource.is_global_fungible_resource_manager() && supply.burned != U256::ZERO
            });
            let burned = fungible.map(|(resource, (supply, _))| (resource, supply.burned));
            let done = TotalsSeed {
                receipts_read,
                uptime_rows,
                vault_ids: ids.held,
                left_vault_ids: ids.left,
                ..TotalsSeed::default()
            };
            return Ok((done, Some(burned.collect())));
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
        out.push((Table::Checkpoint, SUPPLY_KNOWN.to_vec(), Vec::new()))?;
        out.flush()?;
        let done = TotalsSeed {
            receipts_read,
            resources: self.supply.len() as u64,
            from_genesis,
            uptime_rows,
            role_badges,
            implicit_badges,
            vault_ids: ids.held,
            left_vault_ids: ids.left,
        };
        Ok((done, None))
    }
}

/// The totals alone, for a `store` whose other rows are in: reads every receipt from `tip` down to
/// version 1, decoding them in `threads` threads, and writes each resource's totals (from the
/// store's vaults and ids when a receipt is missing) and the [`SUPPLY_KNOWN`] mark, the
/// validators' epochs, and when each id first entered each vault. The badges and their marks need
/// every receipt. Rows and marks a seed cut short left are removed first.
///
/// # Errors
/// The node's or the store's; [`SeedError::Receipt`] for a receipt that does not decode,
/// [`SeedError::Badges`] or [`SeedError::Transaction`] for badges that cannot be told,
/// [`SeedError::Supply`] or [`SeedError::Uptime`] for a mint, burn or emission event that does
/// not, or totals no ledger holds.
pub fn seed_totals(
    node: &NodeDb,
    store: &Store,
    tip: u64,
    threads: usize,
) -> Result<TotalsSeed, SeedFailure> {
    let mut totals = Totals::start(node, store)?;
    let reads = totals.reads();
    let receipts = node.receipts();
    let read = receipts.back_parallel(
        tip.saturating_add(1),
        tip,
        threads,
        || {
            let mut reader = reads.reader(receipts);
            move |version, bytes: &[u8]| reader.read(&decode_stored(version, bytes)?, version)
        },
        |version, moved| {
            totals.add(version, moved)?;
            Ok(false)
        },
    )?;
    let (mut done, burned) = totals.finish(tip, read)?;
    if let Some(burned) = burned {
        done.resources = seed_supply(store, tip, &burned)?;
    }
    Ok(done)
}
