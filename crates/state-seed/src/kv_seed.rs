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
//! looked for in the receipts read back from the tip, within the scan budget; a metadata key still
//! without a first sighting is then looked for in its entity's creation receipt. Then each
//! entry's `kv_key`, `kv_key_order` and `kv_entry` rows are written as found; metadata's order
//! rows list the keys one transaction defines by their storage hash, as the Gateway does.

mod collection;
mod dating;
mod rows;
mod verify;
pub(super) use rows::Counting;
pub(super) use verify::verify_versions;

/// A row: its key and value.
type Row = (Vec<u8>, Vec<u8>);

/// Length of a provisional `kv_key` value's head: version (8) and place (4).
const HEAD: usize = 12;

/// What the seed did with one collection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dated {
    /// Entries read (each at its leaf's version), and nodes holding at least one value (a
    /// count row at the tip).
    pub entries: u64,
    pub counts: u64,
    /// Entry versions (the leaf's last write) checked against the receipts: the receipt at the
    /// leaf's version writes the entry; moved back to the last receipt that did (read back);
    /// or left as is. Keys whose first sighting a receipt's creating write gave (with their
    /// place), and those left at their last write, place unknown; and the receipts read back.
    pub versions_confirmed: u64,
    pub versions_corrected: u64,
    pub versions_unverifiable: u64,
    pub first_seen_known: u64,
    pub first_seen_unknown: u64,
    pub scan_versions: u64,
    /// Of the known first sightings, those found in the entity's creation receipt after the
    /// scan back (metadata only).
    pub first_seen_at_creation: u64,
}

#[cfg(test)]
#[path = "kv_seed_tests.rs"]
mod tests;
