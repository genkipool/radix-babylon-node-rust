//! Who first asked for each badge in its access rules, and what each badge the engine gives by
//! itself stands for: the `role_badge`, `role_badge_order` and `implicit_badge` rows the follower
//! writes from genesis (`radixd_indexer`'s `role_badges` and `implicit`). Both keep the first
//! sighting for good, and the node's state does not tell it: only every receipt does, and for the
//! signers every raw transaction. A node that lacks one gets no rows and no mark.
//!
//! The pass reads newest first, so an older sighting takes the place of a newer one, in memory
//! or on disk; how many had asked for a badge by each is counted at the end, in order.

use std::collections::HashMap;

use radixd_index_store::{
    BADGES_FROM_GENESIS, IMPLICIT_FROM_GENESIS, Store, Table, decode_first_seen,
    decode_role_badge_order_key, first_seen_order_key, first_seen_value, u64_value,
};
use radixd_indexer::{implicit_rows, named_badges};
use radixd_ledger_types::{
    LedgerTransactionReceipt, TransactionKind, transaction_hashes, transaction_kind,
};

use crate::SeedFailure;
use crate::chunked::{Chunked, pieces};
use crate::node_db::{NodeDb, RawBack, Receipts};
use crate::rules::{SeedError, SeedRow};

/// Sightings held before they go to disk: the few signers of most transactions are written once
/// for all the ones they sent among these. Some 200 bytes each.
const HELD: usize = 200_000;

/// Bytes of an entity's address.
const ENTITY: usize = 30;

/// What the pass has to read: neither, when the node lacks the first receipt.
#[derive(Clone, Copy)]
pub(crate) struct BadgeReads {
    roles: bool,
    implicit: bool,
}

impl BadgeReads {
    /// A thread's reader over `receipts`.
    pub(crate) fn reader(self, receipts: Receipts<'_>) -> BadgeReader<'_> {
        BadgeReader {
            roles: self.roles,
            raws: self.implicit.then(|| receipts.raw_back()),
        }
    }
}

/// One thread's reader of the badges each transaction makes known.
pub(crate) struct BadgeReader<'n> {
    roles: bool,
    raws: Option<RawBack<'n>>,
}

/// The sightings one transaction makes, none twice.
#[derive(Default)]
pub(crate) struct Known {
    rows: Vec<SeedRow>,
    /// Its raw transaction, which was asked for, is not there.
    no_raw: bool,
}

impl Known {
    pub(crate) const fn is_nothing(&self) -> bool {
        self.rows.is_empty() && !self.no_raw
    }
}

impl BadgeReader<'_> {
    pub(crate) fn read(
        &mut self,
        receipt: &LedgerTransactionReceipt,
        version: u64,
    ) -> Result<Known, SeedFailure> {
        let mut out = Known::default();
        if self.roles {
            let named = named_badges(version, receipt).map_err(SeedError::Badges)?;
            for (place, (badge, entity)) in (0u32..).zip(named) {
                let pair = [&badge[..], entity.as_bytes()].concat();
                let seen = first_seen_value(version, place);
                out.rows.push((Table::RoleBadge, pair, seen));
            }
        }
        if let Some(raws) = &mut self.raws {
            let Some(raw) = raws.at(version)? else {
                out.no_raw = true;
                return Ok(out);
            };
            let refused = |what: String| SeedError::Transaction(version, what);
            let kind = transaction_kind(&raw).ok_or_else(|| refused("its kind".into()))?;
            let hashes = matches!(kind, TransactionKind::User(_))
                .then(|| transaction_hashes(&raw))
                .transpose()
                .map_err(|e| refused(format!("{e:?}")))?;
            let hashes = hashes.as_ref().and_then(|hashes| hashes.as_user());
            let rows = implicit_rows(version, receipt, Some(&kind), hashes);
            let rows = rows.map_err(SeedError::Badges)?.into_iter();
            out.rows
                .extend(rows.map(|(key, value)| (Table::ImplicitBadge, key, value)));
        }
        Ok(out)
    }
}

/// The oldest sightings so far.
pub(crate) struct Badges<'s> {
    store: &'s Store,
    pub(crate) reads: BadgeReads,
    /// Those not written yet, each older than the one on disk.
    held: HashMap<(Table, Vec<u8>), Vec<u8>>,
    limit: usize,
}

impl<'s> Badges<'s> {
    /// None yet; what a seed cut short left is removed.
    pub(crate) fn start(node: &NodeDb, store: &'s Store) -> Result<Self, SeedFailure> {
        store.seed_delete(&[
            (Table::Checkpoint, BADGES_FROM_GENESIS.to_vec()),
            (Table::Checkpoint, IMPLICIT_FROM_GENESIS.to_vec()),
        ])?;
        for table in [
            Table::RoleBadge,
            Table::RoleBadgeOrder,
            Table::ImplicitBadge,
        ] {
            store.seed_clear(table, &[])?;
        }
        let roles = node.receipt(1)?.is_some();
        let reads = BadgeReads {
            roles,
            implicit: roles && node.raw_transaction(1)?.is_some(),
        };
        Ok(Self {
            store,
            reads,
            held: HashMap::new(),
            limit: HELD,
        })
    }

    /// One transaction's sightings, older than every one added before.
    pub(crate) fn add(&mut self, known: Known) -> Result<(), SeedFailure> {
        self.reads.implicit &= !known.no_raw;
        for (table, key, value) in known.rows {
            self.held.insert((table, key), value);
        }
        if self.held.len() >= self.limit {
            self.write()?;
        }
        Ok(())
    }

    fn write(&mut self) -> Result<(), SeedFailure> {
        let mut out = Chunked::new(self.store);
        for ((table, key), value) in self.held.drain() {
            out.push((table, key, value))?;
        }
        Ok(out.flush()?)
    }

    /// Writes the rest and the marks of what was read whole, `from_genesis`, and removes the rows
    /// of what was not. How many of each there are: asked for, and implicit.
    pub(crate) fn finish(mut self, from_genesis: bool) -> Result<(u64, u64), SeedFailure> {
        self.write()?;
        let store = self.store;
        let (mut asked, mut implicit) = (0, 0);
        if from_genesis && self.reads.roles {
            asked = write_order(store)?;
            mark(store, BADGES_FROM_GENESIS)?;
        } else {
            store.seed_clear(Table::RoleBadge, &[])?;
        }
        if from_genesis && self.reads.implicit {
            for piece in pieces(store, Table::ImplicitBadge) {
                implicit += piece?.len() as u64;
            }
            mark(store, IMPLICIT_FROM_GENESIS)?;
        } else {
            store.seed_clear(Table::ImplicitBadge, &[])?;
        }
        Ok((asked, implicit))
    }
}

fn mark(store: &Store, name: &[u8]) -> Result<(), SeedFailure> {
    Ok(store.seed(&[(Table::Checkpoint, name.to_vec(), Vec::new())])?)
}

/// Each badge's entities in the order they asked for it, with how many had by then. How many rows.
fn write_order(store: &Store) -> Result<u64, SeedFailure> {
    let malformed = |table| SeedError::Transaction(0, format!("malformed {table:?} row"));
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::RoleBadge) {
        for (pair, seen) in piece? {
            let split = pair.len().checked_sub(ENTITY);
            let (badge, entity) = split
                .and_then(|at| pair.split_at_checked(at))
                .ok_or_else(|| malformed(Table::RoleBadge))?;
            let (version, place) =
                decode_first_seen(&seen).ok_or_else(|| malformed(Table::RoleBadge))?;
            let key = first_seen_order_key(badge, version, place, entity);
            out.push((Table::RoleBadgeOrder, key, Vec::new()))?;
        }
    }
    out.flush()?;
    let mut rows = 0;
    let mut last: (Vec<u8>, u64) = (Vec::new(), 0);
    for piece in pieces(store, Table::RoleBadgeOrder) {
        for (key, _) in piece? {
            let (badge, ..) = decode_role_badge_order_key(&key)
                .ok_or_else(|| malformed(Table::RoleBadgeOrder))?;
            if last.0 != badge {
                last = (badge.to_vec(), 0);
            }
            last.1 += 1;
            rows += 1;
            out.push((Table::RoleBadgeOrder, key, u64_value(last.1)))?;
        }
    }
    out.flush()?;
    Ok(rows)
}

#[cfg(test)]
#[path = "badges_seed_tests.rs"]
mod tests;
