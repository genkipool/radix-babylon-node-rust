//! How each table is kept, and the sweep that prunes those whose keys begin with their entry
//! (see [`crate::prune`]).

use radixd_index_store::{Rows, Store, Table, split_versioned_key};

use crate::PipelineError;

/// How a table stops growing with the ledger's age, or why it need not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kept {
    /// `entry ‖ version` rows: the sweep leaves each entry its last row at or before the floor.
    LastOfEntry,
    /// `entry ‖ version` rows only the versions after a read look at: the sweep leaves none
    /// before the floor.
    AfterFloor,
    /// Cut by version, oldest first, by its own function here.
    ByVersion,
    /// What exists now, or was ever defined: one row per thing, however often it changes.
    OnePerThing,
    /// One row per write, for good: writes so rare on mainnet that a year of them is a few MB
    /// (measured; docs/phases/F2.md).
    RareWrites,
}

/// How each table is kept: a table added to [`Table`] does not compile until it says.
pub(crate) const fn how_kept(table: Table) -> Kept {
    match table {
        Table::KvEntry
        | Table::KvCount
        | Table::MetadataEntry
        | Table::MetadataCount
        | Table::NfData
        | Table::Substate
        | Table::ResourcePreferenceEntry
        | Table::AuthorizedDepositorEntry
        | Table::LockerTouch
        | Table::ResourceSupply => Kept::LastOfEntry,
        Table::EntityTx | Table::TxMarker => Kept::AfterFloor,
        Table::Round | Table::TxFee | Table::VaultHistory | Table::HistoryByVersion => {
            Kept::ByVersion
        }
        Table::ResourcePreferenceOrder
        | Table::AuthorizedDepositorOrder
        | Table::PackageBlueprintTouch
        | Table::PackageCodeTouch => Kept::RareWrites,
        Table::VaultBalance
        | Table::EntityVault
        | Table::Parent
        | Table::VaultResource
        | Table::Checkpoint
        | Table::NfEntry
        | Table::NfOrder
        | Table::NfLocation
        | Table::NfMint
        | Table::NfMintOrder
        | Table::Schema
        | Table::SchemaOrder
        | Table::BlueprintType
        | Table::NfDataType
        | Table::NfIdType
        | Table::KvKey
        | Table::KvKeyOrder
        | Table::KvType
        | Table::MetadataKey
        | Table::MetadataKeyOrder
        | Table::GlobalEntity
        | Table::ResourcePreference
        | Table::AuthorizedDepositor
        | Table::LockerEntry
        | Table::LockerOf
        | Table::LockerVault
        | Table::PackageCode
        | Table::Subintent
        | Table::ValidatorEpoch
        | Table::RoleBadge
        | Table::RoleBadgeOrder
        | Table::Holding
        | Table::HolderOrder
        | Table::ImplicitBadge
        | Table::SeedPending => Kept::OnePerThing,
    }
}

/// The tables the sweep walks, round and round, in [`Table::ALL`]'s order.
fn swept() -> impl Iterator<Item = Table> {
    let walks = |t: &Table| matches!(how_kept(*t), Kept::LastOfEntry | Kept::AfterFloor);
    Table::ALL.into_iter().filter(walks)
}

/// The table the sweep walks after `table`.
fn swept_after(table: Table) -> Table {
    swept()
        .skip_while(|t| *t != table)
        .nth(1)
        .or_else(|| swept().next())
        .unwrap_or(table)
}

/// Where the sweep stands: the table it is in and the key it goes on from (inclusive, so a run
/// of one entry split between two pieces is still seen whole).
#[derive(Debug)]
pub(crate) struct Sweep {
    table: Table,
    from: Vec<u8>,
}

impl Default for Sweep {
    fn default() -> Self {
        Self {
            table: Table::EntityTx,
            from: Vec::new(),
        }
    }
}

impl Sweep {
    /// The swept rows a cut at `floor` no longer needs, reading at most `limit` keys; it goes on
    /// from where this call stopped.
    ///
    /// # Errors
    /// The store's, or a key too short to hold a state version.
    pub(crate) fn next(
        &mut self,
        store: &Store,
        floor: u64,
        limit: usize,
    ) -> Result<Vec<(Table, Vec<u8>)>, PipelineError> {
        let mut budget = limit;
        let mut out = Vec::new();
        // Each table at most once a call, so a whole short pass ends here.
        for _ in swept() {
            let table = self.table;
            let keys = store
                .keys_from(table, &self.from, budget)
                .map_err(PipelineError::Store)?;
            for (i, key) in keys.iter().enumerate() {
                let (entry, version) =
                    split_versioned_key(key).ok_or(PipelineError::BadSweptKey)?;
                let stale = if how_kept(table) == Kept::AfterFloor {
                    version < floor
                } else {
                    let next = keys.get(i + 1).map(|k| split_versioned_key(k));
                    let next = next
                        .map(|n| n.ok_or(PipelineError::BadSweptKey))
                        .transpose()?;
                    next.is_some_and(|(e, v)| e == entry && v <= floor)
                };
                if stale {
                    out.push((table, key.clone()));
                }
            }
            if keys.len() >= budget {
                // Budget spent: go on from the last key read, whose successor is still unseen
                // (a limit of 1 then reads it alone; the next call, with more, moves on).
                if let Some(last) = keys.last() {
                    self.from.clone_from(last);
                }
                break;
            }
            // The table's end: the next one, from its start.
            budget -= keys.len();
            self.table = swept_after(table);
            self.from.clear();
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
mod tests;
