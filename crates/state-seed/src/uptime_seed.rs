//! The epochs each validator was active in, from the receipts read newest first. A row's totals
//! before it are not known until the older ones are read, so rows are written without them and
//! a walk of the table in order adds them at the end.

use std::collections::HashMap;

use radix_common::prelude::NodeId;
use radixd_index_store::{
    Store, Table, UPTIME_FROM, Uptime, UptimeRow, decode_uptime_key, u64_value, uptime_key,
    uptime_row_of,
};
use radixd_ingest::Emission;

use crate::SeedFailure;
use crate::chunked::{Chunked, Pieces};
use crate::rules::SeedError;

/// Rows the last walk holds at once: up to a kilobyte or so each.
const ROWS_AT_ONCE: usize = 10_000;

/// The rows as the pass goes back: one unfinished per validator, the rest written.
pub(crate) struct Uptimes<'a> {
    store: &'a Store,
    out: Chunked<'a>,
    unfinished: HashMap<NodeId, (u64, UptimeRow)>,
    /// The oldest epoch read.
    oldest: Option<u64>,
}

impl<'a> Uptimes<'a> {
    /// None yet; what a seed cut short left is removed.
    pub(crate) fn start(store: &'a Store) -> Result<Self, SeedFailure> {
        store.seed_delete(&[(Table::Checkpoint, UPTIME_FROM.to_vec())])?;
        store.seed_clear(Table::ValidatorEpoch, &[])?;
        Ok(Self {
            store,
            out: Chunked::new(store),
            unfinished: HashMap::new(),
            oldest: None,
        })
    }

    /// One transaction's emissions, older than every one added before.
    pub(crate) fn add(&mut self, emissions: &[Emission]) -> Result<(), SeedFailure> {
        for emission in emissions {
            self.oldest = Some(emission.epoch);
            let at = uptime_row_of(emission.epoch);
            let (row_at, row) = self
                .unfinished
                .entry(emission.validator)
                .or_insert_with(|| (at, UptimeRow::default()));
            if *row_at != at {
                let whole = std::mem::take(row);
                self.out.push((
                    Table::ValidatorEpoch,
                    uptime_key(&emission.validator.0, *row_at),
                    whole.to_bytes(),
                ))?;
                *row_at = at;
            }
            row.set(emission.epoch, emission.made, emission.missed);
        }
        Ok(())
    }

    /// Writes the rest, each row's totals before it and, last, the [`UPTIME_FROM`] mark (none
    /// when no epoch change was read, unless `from_genesis`). How many rows there are.
    pub(crate) fn finish(mut self, from_genesis: bool) -> Result<u64, SeedFailure> {
        for (validator, (at, row)) in std::mem::take(&mut self.unfinished) {
            let key = uptime_key(&validator.0, at);
            self.out
                .push((Table::ValidatorEpoch, key, row.to_bytes()))?;
        }
        self.out.flush()?;

        let mut rows = 0;
        let mut so_far: Option<([u8; 30], Uptime)> = None;
        let pieces = Pieces {
            store: self.store,
            table: Table::ValidatorEpoch,
            from: Some(Vec::new()),
            size: ROWS_AT_ONCE,
        };
        for piece in pieces {
            for (key, value) in piece? {
                let (validator, _) = decode_uptime_key(&key)
                    .ok_or_else(|| SeedError::BadSubstateKey(key.clone()))?;
                let bad = || SeedError::Uptime(0, NodeId(validator));
                let mut row = UptimeRow::from_bytes(&value).ok_or_else(bad)?;
                row.before = so_far
                    .filter(|(of, _)| *of == validator)
                    .map_or_else(Uptime::default, |(_, totals)| totals);
                so_far = Some((validator, row.after().ok_or_else(bad)?));
                rows += 1;
                if row.before != Uptime::default() {
                    self.out
                        .push((Table::ValidatorEpoch, key, row.to_bytes()))?;
                }
            }
        }
        if let Some(from) = from_genesis.then_some(0).or(self.oldest) {
            self.out
                .push((Table::Checkpoint, UPTIME_FROM.to_vec(), u64_value(from)))?;
        }
        self.out.flush()?;
        Ok(rows)
    }
}

#[cfg(test)]
#[path = "uptime_seed_tests.rs"]
mod tests;
