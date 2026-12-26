//! Key-value stores, metadata and accounts' rules in the seed: each entry read from the node's
//! state, then dated by the receipts. All are map collections written the same way (see
//! [`Collection`]): key-value stores' entries (`kv_*` tables), entities' metadata
//! (`metadata_*` tables), and accounts' resource preferences and authorized depositors
//! (`resource_preference*` and `authorized_depositor*`), which the Gateway orders by their last
//! write instead of their first sighting: every write counts as a "creation" for them, so the
//! dating below gives their last write and its place among that transaction's writes.
//!
//! The state gives an entry's value and its leaf's version, its last write as the state tree
//! saw it; the tree also rewrites leaves whose value does not change, which the Gateway does not
//! count as an update. The substate pass writes each entry to `kv_key`, provisionally: the leaf's
//! version, an unknown place, and the entry. The check that follows reads the receipt at that
//! version: one writing the entry confirms it, and one creating it gives the key's first
//! sighting and its place among that transaction's new keys. Entries it does not settle are
//! looked for in every receipt back from the tip, and then each entry's `kv_key`, `kv_key_order` and `kv_entry` rows are written as found; metadata's order
//! rows list the keys one transaction defines by their storage hash, as the Gateway does.

mod collection;
mod dating;
mod rows;
mod verify;
pub(super) use rows::Counting;
pub(super) use verify::{Entries, EntryWrites, entry_writes};

/// A row: its key and value.
type Row = (Vec<u8>, Vec<u8>);

/// Length of a provisional `kv_key` value's head: version (8) and place (4).
const HEAD: usize = 12;

/// What the seed did with one collection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dated {
    /// Entries read, each at its leaf's version.
    pub entries: u64,
    /// Nodes holding at least one value: a count row each, at the tip.
    pub counts: u64,
    /// Entries whose leaf's version (their last write) is right: the receipt there writes them.
    pub versions_confirmed: u64,
    /// Entries moved back to the last receipt that wrote them, found reading receipts back.
    pub versions_corrected: u64,
    /// Entries left at their leaf's version: the receipts that would tell are pruned.
    pub versions_unverifiable: u64,
    /// Keys first seen where a receipt's creating write says, with their place in it.
    pub first_seen_known: u64,
    /// Keys left as first seen at their last write, their place unknown.
    pub first_seen_unknown: u64,
}

#[cfg(test)]
#[path = "kv_seed_tests.rs"]
mod tests;
