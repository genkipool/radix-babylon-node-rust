//! When each id first entered each vault, and its place among those that entered with it: what
//! the Gateway orders a vault's ids by, and the follower keeps for good in `nf_entry`. The state
//! tells only the last time a held id entered, and nothing of the ones that left, whose place a
//! return must find; only the receipts tell both.
//!
//! The substates' pass writes the held ids, each at its leaf's version and in no known order;
//! this one takes their first entry from the receipts the node keeps, adds the ids that left,
//! and then writes the `nf_order` rows.

use radixd_index_store::{
    Rows as _, Store, Table, decode_first_seen, decode_nf_entry, decode_node_entry_key,
    first_seen_value, nf_entry_value, nf_order_key, nf_order_value, node_entry_key,
};
use radixd_ingest::vault_id_changes;
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::SeedFailure;
use crate::chunked::{Chunked, PIECE, pieces};
use crate::oldest::Oldest;
use crate::pending::PendingTag;
use crate::rules::{SeedError, SeedRow};

/// First byte of the entries' rows while they wait in [`Table::SeedPending`].
const TAG: u8 = PendingTag::VaultId as u8;

/// Ids whose first entry the receipts told.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct VaultIdsSeen {
    /// Held at the tip.
    pub(crate) held: u64,
    /// Gone from the vault since.
    pub(crate) left: u64,
}

/// The ids a receipt puts in vaults, each with its place among them.
pub(crate) fn id_entries(
    receipt: &LedgerTransactionReceipt,
    version: u64,
) -> Result<Vec<SeedRow>, SeedFailure> {
    let changes = vault_id_changes(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    let entered = changes.into_iter().filter(|change| change.deposited);
    Ok((0u32..)
        .zip(entered)
        .map(|(place, change)| {
            let entry = node_entry_key(change.vault.as_bytes(), &change.key);
            let key = [&[TAG][..], &entry].concat();
            (Table::SeedPending, key, first_seen_value(version, place))
        })
        .collect())
}

/// The oldest entry of each id into each vault so far.
pub(crate) struct VaultEntries<'s>(Oldest<'s>);

impl<'s> VaultEntries<'s> {
    /// None yet; what a seed cut short left is removed.
    pub(crate) fn start(store: &'s Store) -> Result<Self, SeedFailure> {
        store.seed_clear(Table::SeedPending, &[TAG])?;
        Ok(Self(Oldest::new(store)))
    }

    /// One transaction's [`id_entries`], older than every one added before.
    pub(crate) fn add(&mut self, entries: Vec<SeedRow>) -> Result<(), SeedFailure> {
        self.0.add(entries)
    }

    /// Dates the held ids, adds the ones that left, and writes the order of the held.
    pub(crate) fn finish(mut self) -> Result<VaultIdsSeen, SeedFailure> {
        self.0.write()?;
        let store = self.0.store;
        let seen = date_entries(store, PIECE)?;
        store.seed_clear(Table::SeedPending, &[TAG])?;
        write_id_order(store)?;
        Ok(seen)
    }
}

fn unreadable(table: Table) -> SeedFailure {
    SeedFailure::NodeLayout(format!("malformed {table:?} row"))
}

/// The entries waiting, `piece` at a time, into `nf_entry`.
fn date_entries(store: &Store, piece: usize) -> Result<VaultIdsSeen, SeedFailure> {
    let mut seen = VaultIdsSeen::default();
    let mut out = Chunked::new(store);
    let mut from = vec![TAG];
    loop {
        let rows = store.rows_from(Table::SeedPending, &from, piece)?;
        let whole = rows.len() == piece;
        for (key, value) in rows {
            let Some((&TAG, entry)) = key.split_first() else {
                out.flush()?;
                return Ok(seen);
            };
            let (version, place) =
                decode_first_seen(&value).ok_or_else(|| unreadable(Table::SeedPending))?;
            let held = store.lookup(Table::NfEntry, entry)?.is_some();
            *(if held { &mut seen.held } else { &mut seen.left }) += 1;
            let row = nf_entry_value(version, place, held);
            out.push((Table::NfEntry, entry.to_vec(), row))?;
            from = key;
        }
        if !whole {
            out.flush()?;
            return Ok(seen);
        }
        // The smallest key after the piece's last.
        from.push(0);
    }
}

/// Each vault's held ids by first entry. The ones that left get their row if they return.
fn write_id_order(store: &Store) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::NfEntry) {
        for (entry, value) in piece? {
            let bad = || unreadable(Table::NfEntry);
            let (vault, id) = decode_node_entry_key(&entry).ok_or_else(bad)?;
            let (version, place, held) = decode_nf_entry(&value).ok_or_else(bad)?;
            if held {
                let key = nf_order_key(&vault, version, place);
                out.push((Table::NfOrder, key, nf_order_value(true, id)))?;
            }
        }
    }
    Ok(out.flush()?)
}

#[cfg(test)]
#[path = "vault_ids_seed_tests.rs"]
mod tests;
