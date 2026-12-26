//! The one pass over the node's receipts, from the tip down to genesis (or to the oldest the node
//! keeps), that every step of the seed shares: reading and decoding them is most of what a seed
//! costs, so each is read once for all. It dates the rows whose own receipt did not settle them
//! (balances, locations, mints and their data, and entries), and adds up what only every receipt
//! tells (see [`Totals`]).

use radix_common::prelude::NodeId;
use radixd_ingest::vault_balance_writes;

use crate::kv_seed::{Entries, EntryWrites, entry_writes};
use crate::mints::{Mints, data_events, mint_events};
use crate::pending::Source;
use crate::supply_seed::Burned;
use crate::totals_seed::{Moved, Reader, Totals};
use crate::verify_versions::{Balances, Locations, location_events};
use crate::wanted::Wanted;
use crate::{SeedFailure, SeedReport, decode_stored};

/// The rows the receipts at their own versions did not settle.
pub(super) struct Waiting<'s> {
    pub(super) balances: Balances<'s>,
    pub(super) locations: Locations<'s>,
    pub(super) mints: Mints<'s>,
    pub(super) entries: Entries<'s>,
}

/// What one receipt tells that some row may wait on, and what it adds to the totals.
struct Told {
    vaults: Vec<NodeId>,
    locations: Vec<Vec<u8>>,
    mints: Vec<(Vec<u8>, u32)>,
    data: Vec<Vec<u8>>,
    entries: Vec<EntryWrites>,
    moved: Option<Moved>,
}

impl Told {
    /// `None` for a receipt that tells nothing of use, as most do.
    fn by(
        version: u64,
        bytes: &[u8],
        wanted: &Wanted,
        reader: &mut Reader<'_>,
    ) -> Result<Option<Self>, SeedFailure> {
        let receipt = decode_stored(version, bytes)?;
        let mut vaults = vault_balance_writes(&receipt);
        vaults.retain(|vault| wanted.has(vault.as_bytes()));
        let locations = location_events(&receipt, version)?.into_iter();
        let mints = mint_events(&receipt, version)?.into_iter();
        let data = data_events(&receipt, version)?.into_iter();
        let mut entries = entry_writes(&receipt, version)?;
        for writes in &mut entries {
            writes.retain(|key, _| wanted.has(key));
        }
        let told = Self {
            vaults,
            locations: locations.filter(|event| wanted.has(event)).collect(),
            mints: mints.filter(|(key, _)| wanted.has(key)).collect(),
            data: data.filter(|key| wanted.has(key)).collect(),
            entries,
            moved: reader.read(&receipt, version)?,
        };
        let nothing = told.vaults.is_empty()
            && told.locations.is_empty()
            && told.mints.is_empty()
            && told.data.is_empty()
            && told.entries.iter().all(EntryWrites::is_empty)
            && told.moved.is_none();
        Ok((!nothing).then_some(told))
    }
}

/// Reads every receipt from the report's tip down, decoding them in `threads` threads, newest
/// first for the rows: the first that writes one below its leaf's version is its last real write.
/// What they say was burned, when they do not reach genesis (see [`Totals::finish`]).
pub(super) fn read_receipts(
    from: Source<'_, '_>,
    threads: usize,
    mut waiting: Waiting<'_>,
    report: &mut SeedReport,
) -> Result<Option<Burned>, SeedFailure> {
    let Source { node, store, .. } = from;
    let mut wanted = Wanted::new();
    waiting.balances.want(&mut wanted)?;
    waiting.locations.want(&mut wanted)?;
    waiting.mints.want(&mut wanted)?;
    waiting.entries.want(&mut wanted)?;
    let mut totals = Totals::start(node, store)?;
    let reads = totals.reads();
    let receipts = node.receipts();
    let read = receipts.back_parallel(
        report.tip.saturating_add(1),
        report.tip,
        threads,
        || {
            let mut reader = reads.reader(receipts);
            let wanted = &wanted;
            move |version, bytes: &[u8]| Told::by(version, bytes, wanted, &mut reader)
        },
        |version, told| {
            waiting.balances.apply(version, &told.vaults, report)?;
            waiting.locations.apply(version, &told.locations, report)?;
            waiting
                .mints
                .apply(version, told.mints, &told.data, report)?;
            waiting.entries.apply(version, told.entries)?;
            if let Some(moved) = told.moved {
                totals.add(version, moved)?;
            }
            Ok(false)
        },
    )?;
    waiting.balances.finish(report)?;
    waiting.locations.finish(report)?;
    waiting.mints.finish(report)?;
    waiting.entries.finish(store, report)?;
    let burned;
    (report.totals, burned) = totals.finish(report.tip, read)?;
    Ok(burned)
}
