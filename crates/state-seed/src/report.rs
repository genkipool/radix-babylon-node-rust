use std::time::{Duration, Instant};

use radixd_index_store::StoreError;
use radixd_ledger_types::{LedgerHashes, RoundInfo};

use crate::rules::SeedError;
use crate::{Dated, MarkerSeed, TotalsSeed};

/// Why a seed stopped. Running it again redoes it from the start (its writes are absolute).
#[derive(Debug)]
pub enum SeedFailure {
    /// The node's database does not open or read.
    Node(rocksdb::Error),
    /// The index's own store refused or failed.
    Store(StoreError),
    /// A row of the node's that cannot be turned into the index's.
    Rule(SeedError),
    /// The node's database is not laid out as expected (a family missing, a bad key).
    NodeLayout(String),
    /// The node's database holds no committed transaction.
    EmptyNode,
    /// No epoch ended in the last `searched` versions the node still holds.
    NoEpochStart {
        /// The node's last version.
        tip: u64,
        /// How many versions back from it were read.
        searched: u64,
    },
    /// No round update in the last `searched` versions the node still holds.
    NoRoundUpdate {
        /// The node's last version.
        tip: u64,
        /// How many versions back from it were read.
        searched: u64,
    },
    /// The view is not one ledger version: fungible vaults with a balance and fungible vaults
    /// with an owner do not match (a view without the node's write-ahead log, for one).
    Inconsistent {
        /// Fungible vaults with a balance.
        balances: u64,
        /// Fungible vaults with an owner.
        owned: u64,
    },
}

/// The databases' words as they are; the rest by their names.
impl std::fmt::Display for SeedFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Node(e) => write!(f, "{e}"),
            Self::Store(e) => write!(f, "{e}"),
            Self::NodeLayout(text) => f.write_str(text),
            Self::Rule(e) => write!(f, "{e:?}"),
            other => write!(f, "{other:?}"),
        }
    }
}

impl From<rocksdb::Error> for SeedFailure {
    fn from(e: rocksdb::Error) -> Self {
        Self::Node(e)
    }
}

impl From<StoreError> for SeedFailure {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

impl From<SeedError> for SeedFailure {
    fn from(e: SeedError) -> Self {
        Self::Rule(e)
    }
}

/// One step of a seed's verification. Memory is the whole process's, in KiB; `None` where
/// `/proc/self/status` cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyStep {
    /// What it verified.
    pub name: &'static str,
    /// How long it took.
    pub time: Duration,
    /// Resident memory when it ended.
    pub rss_kib: Option<u64>,
    /// The most resident memory the process had held by then.
    pub peak_kib: Option<u64>,
}

/// The process's resident memory and its peak so far, in KiB, from `/proc/self/status`.
fn memory_kib() -> (Option<u64>, Option<u64>) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// Runs one verification step and notes it in the report.
pub(super) fn verify_step<T>(
    report: &mut SeedReport,
    name: &'static str,
    step: impl FnOnce(&mut SeedReport) -> Result<T, SeedFailure>,
) -> Result<T, SeedFailure> {
    let started = Instant::now();
    let done = step(report)?;
    let (rss_kib, peak_kib) = memory_kib();
    report.verify_steps.push(VerifyStep {
        name,
        time: started.elapsed(),
        rss_kib,
        peak_kib,
    });
    Ok(done)
}

/// What a seed did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedReport {
    /// The node's tip: the version the tables now stand at.
    pub tip: u64,
    /// The epoch start verification restarts from.
    pub epoch_start: u64,
    /// The ledger's roots at that epoch start.
    pub epoch_start_roots: Option<LedgerHashes>,
    /// Substates read.
    pub substates_read: u64,
    /// Vaults' balance rows written.
    pub vault_balances: u64,
    /// Vaults' resource rows written.
    pub vault_resources: u64,
    /// Parent rows written.
    pub parents: u64,
    /// Owner–resource–vault rows written.
    pub entity_vaults: u64,
    /// Records of vaults that no longer exist (skipped).
    pub gone_vaults: u64,
    /// Time of the pass over the substates.
    pub substates_time: Duration,
    /// Time of the pass over the ancestry records.
    pub ancestry_time: Duration,
    /// Balances whose leaf's version (the state tree's last write) is right: the receipt there
    /// changes them.
    pub balance_versions_confirmed: u64,
    /// Balances moved back to their last real change: the leaf's write left the value as it was.
    pub balance_versions_corrected: u64,
    /// Balances left at their leaf's version: no receipt the node keeps could tell.
    pub balance_versions_unverifiable: u64,
    /// Time of the whole verification.
    pub verify_time: Duration,
    /// Each step of the verification, in order, with what it took and the process's memory
    /// when it ended: to tell which step holds memory on a large ledger.
    pub verify_steps: Vec<VerifyStep>,
    /// Vaults whose place in their creating transaction came from its receipt.
    pub creation_order_known: u64,
    /// Vaults whose creating receipt is pruned: their place stays unknown.
    pub creation_order_unknown: u64,
    /// Time of reading those places.
    pub creation_order_time: Duration,
    /// The round the seeded index stands in.
    pub round: Option<RoundInfo>,
    /// Ids held in non-fungible vaults. When each first entered its vault, and in what order, is
    /// read from the receipts: `totals.vault_ids` tells of how many.
    pub nf_ids: u64,
    /// Burned ids (their tombstones in the resources' data), each with its burn version read
    /// from its leaf.
    pub nf_burned: u64,
    /// Held ids whose vault's resource was not read before them: no location written (0
    /// expected, as a node's `TypeInfo` sorts before its ids).
    pub nf_ids_without_resource: u64,
    /// Ids whose location's version (the leaf's last write) is right: the receipt there deposits
    /// the id into its vault or burns it.
    pub location_versions_confirmed: u64,
    /// Ids moved back to the last receipt that did so, found reading receipts back.
    pub location_versions_corrected: u64,
    /// Ids left at their leaf's version (pruned receipts).
    pub location_versions_unverifiable: u64,
    /// Ids in the resources' data: each minted once, and burned ones keep their tombstone.
    pub nf_minted: u64,
    /// Ids whose mint is at their leaf's version: the receipt there creates the entry, and gives
    /// its place among that receipt's mints.
    pub mint_versions_confirmed: u64,
    /// Ids whose mint was moved back to the receipt that creates the entry.
    pub mint_versions_corrected: u64,
    /// Ids whose mint was left at their leaf's version, place unknown.
    pub mint_versions_unverifiable: u64,
    /// Ids whose data's version (their `nf_data` row, at the same leaf as their `nf_mint` row,
    /// checked in the same passes) is right: the receipt there writes the data.
    pub data_versions_confirmed: u64,
    /// Ids whose data was moved back to the last receipt that wrote it (read back with the
    /// mints, which end at the mint, itself a data write).
    pub data_versions_corrected: u64,
    /// Ids whose data was left at their leaf's version (pruned receipts).
    pub data_versions_unverifiable: u64,
    /// Schemas nodes store, for reading ids' data as the Gateway does.
    pub schemas: u64,
    /// Types named by blueprint interfaces, for the same.
    pub blueprint_types: u64,
    /// Non-fungible resources' data types, for the same.
    pub nf_data_types: u64,
    /// Schemas their entity stored in the same transaction as another, their order read from
    /// that receipt.
    pub schema_ties_ordered: u64,
    /// Those whose receipt is pruned or does not name them all: ordered as receipts were seen
    /// to (see `schemas_seed`).
    pub schema_ties_unverifiable: u64,
    /// Key-value stores' entries, each at its leaf's version, first seen there, place unknown.
    pub kv_entries: u64,
    /// Stores holding at least one value: a count row each, at the tip.
    pub kv_counts: u64,
    /// Stores whose key and value types were read.
    pub kv_types: u64,
    /// Entries whose leaf's version (their last write) is right: the receipt there writes them.
    pub kv_versions_confirmed: u64,
    /// Entries moved back to the last receipt that wrote them, found reading receipts back.
    pub kv_versions_corrected: u64,
    /// Entries left at their leaf's version.
    pub kv_versions_unverifiable: u64,
    /// Keys first seen where a receipt's creating write says, with their place in it.
    pub kv_first_seen_known: u64,
    /// Keys left as first seen at their last write, their place unknown.
    pub kv_first_seen_unknown: u64,
    /// Global entities' metadata entries, read and dated as the key-value stores' entries are.
    pub metadata: Dated,
    /// Accounts' resource preferences, read and dated as metadata is, by their last write:
    /// `first_seen_known` counts those whose place among that transaction's writes a receipt
    /// gave.
    pub resource_preferences: Dated,
    /// Accounts' authorized depositors, the same way.
    pub authorized_depositors: Dated,
    /// Account lockers' entries: an account's claims in a locker.
    pub locker_entries: u64,
    /// The vaults read from those entries' stores.
    pub locker_vaults: u64,
    /// The touches of lockers dated (see `lockers_seed`).
    pub locker_touches: u64,
    /// Packages' blueprint order (see `blueprints_seed`): touch rows written.
    pub blueprint_touches: u64,
    /// (Package, version) groups whose receipt named every blueprint dated there.
    pub blueprint_versions_confirmed: u64,
    /// Blueprints dated at a version whose receipt does not name them.
    pub blueprint_keys_unconfirmed: u64,
    /// (Package, version) groups with no receipt to tell their blueprints' order.
    pub blueprint_versions_unverifiable: u64,
    /// Packages' code order (see `codes_seed`): touch rows written.
    pub code_touches: u64,
    /// (Package, version) groups whose receipt named every code dated there.
    pub code_versions_confirmed: u64,
    /// Codes dated at a version whose receipt does not name them.
    pub code_keys_unconfirmed: u64,
    /// (Package, version) groups with no receipt to tell their codes' order.
    pub code_versions_unverifiable: u64,
    /// Original codes copied from the node's state, once per hash.
    pub codes_kept: u64,
    /// Bytes of those codes.
    pub code_bytes: u64,
    /// VM types with no original code.
    pub codes_missing: u64,
    /// Subintents finalized up to the tip.
    pub subintents: u64,
    /// Those left out because their transaction's identifiers are pruned.
    pub subintents_unverifiable: u64,
    /// Resources' supply totals (see `totals_seed` and `supply_seed`).
    pub totals: TotalsSeed,
    /// What `/stream/transactions` filters by, of the newest transactions (see `markers_seed`).
    pub markers: MarkerSeed,
    /// Holders' amounts of each resource (see `holders_seed`).
    pub holdings: u64,
    /// Global entities, each dated by its `TypeInfo`'s leaf (its creation).
    pub global_entities: u64,
    /// Substates entity details read (`substate`), each dated by its leaf.
    pub details_substates: u64,
    /// State-tree leaves looked up (balance versions, creation versions, ids).
    pub leaf_lookups: u64,
    /// Tree nodes those lookups read.
    pub tree_reads: u64,
    /// Time of those lookups (inside the passes' times above).
    pub leaf_time: Duration,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_told_in_the_words_of_what_failed() {
        let store = StoreError::AlreadyFollowing { cursor: 7 };
        let words = store.to_string();
        assert_eq!(SeedFailure::Store(store).to_string(), words);
        let layout = SeedFailure::NodeLayout("no family".into());
        assert_eq!(layout.to_string(), "no family");
        assert_eq!(SeedFailure::EmptyNode.to_string(), "EmptyNode");
        let rule = SeedFailure::from(SeedError::BadNodeKey(vec![7]));
        assert_eq!(rule.to_string(), "BadNodeKey([7])");
    }

    #[test]
    fn a_node_database_that_does_not_open_is_told_in_rocksdb_s_words() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        let error = rocksdb::DB::open_default(&file).unwrap_err();
        let words = error.to_string();
        assert_eq!(SeedFailure::from(error).to_string(), words);
    }
}
