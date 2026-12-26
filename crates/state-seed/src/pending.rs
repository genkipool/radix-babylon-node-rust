//! Entries a seed step keeps while it reads receipts back for them, with a memory bound.
//!
//! A step first checks each row against the receipt at its own version; the ones that receipt
//! does not settle wait here until the scan back reaches the receipt that does. On mainnet that
//! is over a million key-value and metadata entries, and the number grows with the ledger, so
//! each map holds entries in memory only while their estimated size fits a budget shared by the
//! step's maps. The rest go to the index's [`Table::SeedPending`] (tagged per map), which a
//! Bloom filter keeps cheap to probe for the many keys that are not there, and which is emptied
//! once the step is done with it (plan F2-7: memory bounded by construction).

use std::cell::Cell;
use std::collections::HashMap;

use radixd_index_store::{Rows, Store, Table};

use crate::SeedFailure;
use crate::chunked::PIECE;
use crate::node_db::NodeDb;
use crate::wanted::Wanted;

/// Bytes of pending entries a step holds in memory, all its maps together, when none are named:
/// what a mainnet seed needed of them stays under its 4 GiB budget with room to spare, and past
/// it the entries go to disk.
pub const DEFAULT_PENDING_BUDGET: usize = 128 << 20;

/// What one entry is taken to cost in memory beyond its key's and value's own bytes: the hash
/// table's slot and control byte, and the key's allocation (measured by the caller's growth, not
/// exactly: a bound, not an account).
const ENTRY_OVERHEAD: usize = 64;

/// Spilled rows written per atomic write.
const SPILL_CHUNK: usize = 10_000;

/// A value kept in a pending map, with its fixed bytes in [`Table::SeedPending`].
pub(crate) trait Spill: Sized {
    fn to_bytes(&self) -> Vec<u8>;
    fn from_bytes(bytes: &[u8]) -> Option<Self>;
}

impl Spill for () {
    fn to_bytes(&self) -> Vec<u8> {
        Vec::new()
    }
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytes.is_empty().then_some(())
    }
}

impl Spill for u64 {
    fn to_bytes(&self) -> Vec<u8> {
        self.to_be_bytes().to_vec()
    }
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(u64::from_be_bytes)
    }
}

/// Where every step of the check reads and writes.
#[derive(Clone, Copy)]
pub(crate) struct Source<'n, 's> {
    pub(crate) node: &'n NodeDb,
    pub(crate) store: &'s Store,
    pub(crate) budget: &'s Budget,
}

/// The memory a step's maps share, in estimated bytes.
#[derive(Debug)]
pub(crate) struct Budget {
    left: Cell<usize>,
}

impl Budget {
    pub(crate) fn new(bytes: usize) -> Self {
        Self {
            left: Cell::new(bytes),
        }
    }

    fn take(&self, bytes: usize) -> bool {
        let left = self.left.get();
        let fits = bytes <= left;
        if fits {
            self.left.set(left - bytes);
        }
        fits
    }

    fn give(&self, bytes: usize) {
        self.left.set(self.left.get() + bytes);
    }
}

/// The tag of each pending map, its rows' first byte in [`Table::SeedPending`]. Every map of
/// the seed has its own: [`Pending::new`] deletes the rows under its tag first, so two maps
/// sharing one would wipe each other. Kept in this one enum so rustc refuses a repeated value
/// (E0081); values never change, as a seed cut short leaves rows under them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum PendingTag {
    /// Ids' locations (the versions step).
    Location = 1,
    /// Ids' mints (the mints step).
    Mint = 2,
    /// Ids' data writes (the mints step).
    MintData = 3,
    /// Vault balances not yet indexed (the versions step).
    Balance = 4,
    /// Ids' first entries into vaults (the totals step, which writes its rows itself).
    VaultId = 5,
    /// Key-value store entries being dated.
    DatingKv = 10,
    /// Metadata entries being dated.
    DatingMetadata = 11,
    /// Resource preference entries being dated.
    DatingResourcePreferences = 12,
    /// Authorized depositor entries being dated.
    DatingAuthorizedDepositors = 13,
}

/// One map of pending entries: in memory while the budget lasts, in [`Table::SeedPending`]
/// under `tag` past it. A key is in one place or the other, never both.
pub(crate) struct Pending<'a, V> {
    store: &'a Store,
    budget: &'a Budget,
    tag: u8,
    memory: HashMap<Vec<u8>, V>,
    /// Rows written to the table and not removed since.
    spilled: u64,
    /// Rows bound for the table, written `SPILL_CHUNK` at a time and before any read of it.
    unwritten: Vec<(Table, Vec<u8>, Vec<u8>)>,
    /// Rows of the table read at once when walking it: `PIECE` (smaller in tests).
    piece: usize,
}

impl<'a, V: Spill> Pending<'a, V> {
    /// An empty map under `tag`. Rows a seed cut short left under it are deleted first.
    pub(crate) fn new(
        store: &'a Store,
        budget: &'a Budget,
        tag: PendingTag,
    ) -> Result<Self, SeedFailure> {
        let tag = tag as u8;
        store.seed_clear(Table::SeedPending, &[tag])?;
        Ok(Self {
            store,
            budget,
            tag,
            memory: HashMap::new(),
            spilled: 0,
            unwritten: Vec::new(),
            piece: PIECE,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_piece(mut self, piece: usize) -> Self {
        self.piece = piece;
        self
    }

    fn cost(key: &[u8]) -> usize {
        key.len() + size_of::<V>() + ENTRY_OVERHEAD
    }

    fn row_key(&self, key: &[u8]) -> Vec<u8> {
        [&[self.tag][..], key].concat()
    }

    /// Entries held, in memory and on disk.
    pub(crate) fn len(&self) -> u64 {
        self.memory.len() as u64 + self.spilled
    }

    /// Adds an entry whose key is not in the map yet (each caller adds a row's key once).
    pub(crate) fn insert(&mut self, key: Vec<u8>, value: V) -> Result<(), SeedFailure> {
        if self.budget.take(Self::cost(&key)) {
            self.memory.insert(key, value);
            return Ok(());
        }
        self.spilled += 1;
        let row = (Table::SeedPending, self.row_key(&key), value.to_bytes());
        self.unwritten.push(row);
        if self.unwritten.len() >= SPILL_CHUNK {
            self.write_out()?;
        }
        Ok(())
    }

    fn write_out(&mut self) -> Result<(), SeedFailure> {
        if !self.unwritten.is_empty() {
            self.store.seed(&self.unwritten)?;
            self.unwritten.clear();
        }
        Ok(())
    }

    fn read(&mut self, key: &[u8]) -> Result<Option<V>, SeedFailure> {
        if self.spilled == 0 {
            return Ok(None);
        }
        self.write_out()?;
        let Some(bytes) = self.store.lookup(Table::SeedPending, &self.row_key(key))? else {
            return Ok(None);
        };
        V::from_bytes(&bytes)
            .map(Some)
            .ok_or_else(|| SeedFailure::NodeLayout("a malformed seed_pending row".into()))
    }

    /// Lets `change` see and change `key`'s entry, if the map holds it; a changed entry on
    /// disk is written back. Gives what `change` gave.
    pub(crate) fn update<R>(
        &mut self,
        key: &[u8],
        change: impl FnOnce(&mut V) -> R,
    ) -> Result<Option<R>, SeedFailure> {
        if let Some(value) = self.memory.get_mut(key) {
            return Ok(Some(change(value)));
        }
        let Some(mut value) = self.read(key)? else {
            return Ok(None);
        };
        let before = value.to_bytes();
        let out = change(&mut value);
        let after = value.to_bytes();
        if after != before {
            self.store
                .seed(&[(Table::SeedPending, self.row_key(key), after)])?;
        }
        Ok(Some(out))
    }

    /// Takes `key`'s entry out, if the map holds it and `take` says so.
    pub(crate) fn take_if(
        &mut self,
        key: &[u8],
        take: impl FnOnce(&V) -> bool,
    ) -> Result<Option<V>, SeedFailure> {
        match self.update(key, |value| take(value))? {
            Some(true) => self.remove(key),
            _ => Ok(None),
        }
    }

    /// Adds every key to `wanted`.
    pub(crate) fn want(&mut self, wanted: &mut Wanted) -> Result<(), SeedFailure> {
        self.for_each(|key, _| {
            wanted.add(key);
            Ok(())
        })
    }

    /// Takes `key`'s entry out, if the map holds it.
    pub(crate) fn remove(&mut self, key: &[u8]) -> Result<Option<V>, SeedFailure> {
        if let Some(value) = self.memory.remove(key) {
            self.budget.give(Self::cost(key));
            return Ok(Some(value));
        }
        let Some(value) = self.read(key)? else {
            return Ok(None);
        };
        self.store
            .seed_delete(&[(Table::SeedPending, self.row_key(key))])?;
        self.spilled -= 1;
        Ok(Some(value))
    }

    /// Calls `each` with every entry, memory first then disk in key order, at most `PIECE`
    /// rows of disk read at once.
    pub(crate) fn for_each(
        &mut self,
        mut each: impl FnMut(&[u8], &V) -> Result<(), SeedFailure>,
    ) -> Result<(), SeedFailure> {
        for (key, value) in &self.memory {
            each(key, value)?;
        }
        self.on_disk(|key, value| each(key, &value))
    }

    fn on_disk(
        &mut self,
        mut each: impl FnMut(&[u8], V) -> Result<(), SeedFailure>,
    ) -> Result<(), SeedFailure> {
        if self.spilled == 0 {
            return Ok(());
        }
        self.write_out()?;
        let mut from = vec![self.tag];
        loop {
            let rows = self
                .store
                .rows_from(Table::SeedPending, &from, self.piece)?;
            let mut last = None;
            for (row, bytes) in &rows {
                if row.first() != Some(&self.tag) {
                    return Ok(());
                }
                let value = V::from_bytes(bytes).ok_or_else(|| {
                    SeedFailure::NodeLayout("a malformed seed_pending row".into())
                })?;
                each(&row[1..], value)?;
                last = Some(row);
            }
            match last {
                Some(last) if rows.len() == self.piece => from = [&last[..], &[0][..]].concat(),
                _ => return Ok(()),
            }
        }
    }

    /// Takes every entry out in key order (the ones in memory, then the ones on disk), calling
    /// `each` with it, and empties the map's rows on disk.
    pub(crate) fn drain(
        &mut self,
        mut each: impl FnMut(Vec<u8>, V) -> Result<(), SeedFailure>,
    ) -> Result<(), SeedFailure> {
        let mut memory: Vec<_> = std::mem::take(&mut self.memory).into_iter().collect();
        memory.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        for (key, value) in memory {
            self.budget.give(Self::cost(&key));
            each(key, value)?;
        }
        self.on_disk(|key, value| each(key.to_vec(), value))?;
        self.clear()
    }

    /// Empties the map's rows on disk.
    pub(crate) fn clear(&mut self) -> Result<(), SeedFailure> {
        self.unwritten.clear();
        if self.spilled > 0 {
            self.store.seed_clear(Table::SeedPending, &[self.tag])?;
            self.spilled = 0;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "pending_tests.rs"]
mod tests;
