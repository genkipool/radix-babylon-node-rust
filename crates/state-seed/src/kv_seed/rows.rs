//! An entry's provisional rows as the substate pass reads it, and each node's count of entries
//! holding a value.

use radix_common::prelude::NodeId;
use radixd_index_store::{MINT_PLACE_UNKNOWN, kv_entry_value, nf_mint_value};
use radixd_ingest::AUTHORIZED_DEPOSITORS_PARTITION;

use super::Dated;
use super::collection::{AUTHORIZED_DEPOSITORS, Collection, KV, METADATA, RESOURCE_PREFERENCES};
use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::{KvEntry, VaultFact, node_key};
use crate::{SeedFailure, SeedReport};

/// An entry as it stands, at its leaf's version, provisionally in the collection's key table
/// (see the module's notes); and its node's count of entries holding a value.
pub(super) fn entry_rows(
    node: &NodeDb,
    tip: u64,
    of: &Collection,
    KvEntry {
        store,
        key,
        sort,
        value,
        locked,
    }: KvEntry,
    counting: &mut Option<(NodeId, u64)>,
    out: &mut Chunked<'_>,
    tally: &mut Dated,
) -> Result<(), SeedFailure> {
    // A node's entries come together: its count is done when another node's begin.
    if counting.is_some_and(|(counted, _)| counted != store) {
        count_row(tip, of, counting.take(), out, tally)?;
    }
    counting.get_or_insert((store, 0)).1 += u64::from(value.is_some());
    tally.entries += 1;
    let leaf = node.upsert_version(tip, (node_key(&store), of.partition, sort))?;
    out.push((
        of.key,
        [store.as_bytes(), &key[..]].concat(),
        [
            nf_mint_value(leaf, MINT_PLACE_UNKNOWN),
            kv_entry_value(value.as_deref(), locked),
        ]
        .concat(),
    ))?;
    Ok(())
}

/// A node's count of entries holding a value, at the tip (none for a node with none: a count
/// is 0 until its first row).
pub(super) fn count_row(
    tip: u64,
    of: &Collection,
    count: Option<(NodeId, u64)>,
    out: &mut Chunked<'_>,
    tally: &mut Dated,
) -> Result<(), SeedFailure> {
    let (Some((store, count)), Some(table)) = (count.filter(|(_, c)| *c > 0), of.count) else {
        return Ok(());
    };
    tally.counts += 1;
    out.push((
        table,
        [store.as_bytes(), &tip.to_be_bytes()[..]].concat(),
        count.to_be_bytes().to_vec(),
    ))?;
    Ok(())
}

/// The node whose entries are being read in each collection, and its count of entries
/// holding a value so far (a node's entries come together in the node's substates).
#[derive(Debug, Default)]
pub(crate) struct Counting {
    kv: Option<(NodeId, u64)>,
    metadata: Option<(NodeId, u64)>,
    /// Accounts' rules keep no count: their running node, unused.
    rules: Option<(NodeId, u64)>,
}

impl Counting {
    /// An entry of a map collection: a key-value store's, a metadata entry or an account's
    /// rule; any other fact is left alone.
    pub(crate) fn entry(
        &mut self,
        at: (&NodeDb, u64),
        fact: VaultFact,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        match fact {
            VaultFact::Kv(entry) => self.kv(at, entry, out, report),
            VaultFact::Metadata(entry) => self.metadata(at, entry, out, report),
            VaultFact::AccountRule { partition, entry } => {
                self.account_rule(at, (partition, entry), out, report)
            }
            _ => Ok(()),
        }
    }

    /// A key-value store's entry ([`entry_rows`] of [`KV`]), counted in the report's `kv_*`.
    fn kv(
        &mut self,
        (node, tip): (&NodeDb, u64),
        entry: KvEntry,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let mut tally = Dated::default();
        entry_rows(node, tip, &KV, entry, &mut self.kv, out, &mut tally)?;
        report.kv_entries += tally.entries;
        report.kv_counts += tally.counts;
        Ok(())
    }

    /// A metadata entry ([`entry_rows`] of [`METADATA`]).
    fn metadata(
        &mut self,
        (node, tip): (&NodeDb, u64),
        entry: KvEntry,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        entry_rows(
            node,
            tip,
            &METADATA,
            entry,
            &mut self.metadata,
            out,
            &mut report.metadata,
        )
    }

    /// An account's resource preference or authorized depositor ([`entry_rows`] of
    /// [`RESOURCE_PREFERENCES`] or [`AUTHORIZED_DEPOSITORS`]).
    fn account_rule(
        &mut self,
        (node, tip): (&NodeDb, u64),
        (partition, entry): (u8, KvEntry),
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let (of, tally) = if partition == AUTHORIZED_DEPOSITORS_PARTITION {
            (&AUTHORIZED_DEPOSITORS, &mut report.authorized_depositors)
        } else {
            (&RESOURCE_PREFERENCES, &mut report.resource_preferences)
        };
        entry_rows(node, tip, of, entry, &mut self.rules, out, tally)
    }

    /// The last nodes' counts, once every substate is read.
    pub(crate) fn finish(
        self,
        tip: u64,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let mut tally = Dated::default();
        count_row(tip, &KV, self.kv, out, &mut tally)?;
        report.kv_counts += tally.counts;
        count_row(tip, &METADATA, self.metadata, out, &mut report.metadata)
    }
}
