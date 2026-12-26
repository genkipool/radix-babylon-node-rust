use std::time::{Duration, Instant};

use radixd_index_store::StoreError;
use radixd_ledger_types::{LedgerHashes, RoundInfo};

use crate::rules::SeedError;
use crate::{Dated, MarkerSeed, TotalsSeed};

/// Why a seed stopped. Running it again redoes it from the start (its writes are absolute).
#[derive(Debug)]
pub enum SeedFailure {
    Node(rocksdb::Error),
    Store(StoreError),
    Rule(SeedError),
    /// The node's database is not laid out as expected (a family missing, a bad key).
    NodeLayout(String),
    /// The node's database holds no committed transaction.
    EmptyNode,
    /// No epoch ended in the last `searched` versions the node still holds.
    NoEpochStart {
        tip: u64,
        searched: u64,
    },
    /// No round update in the last `searched` versions the node still holds.
    NoRoundUpdate {
        tip: u64,
        searched: u64,
    },
    /// The view is not one ledger version: fungible vaults with a balance and fungible vaults
    /// with an owner do not match (a view without the node's write-ahead log, for one).
    Inconsistent {
        balances: u64,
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

/// One step of a seed's verification: its name, time, and the process's resident memory and
/// its peak so far when the step ended (KiB; `None` where `/proc/self/status` cannot be read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyStep {
    pub name: &'static str,
    pub time: Duration,
    pub rss_kib: Option<u64>,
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
    /// The epoch start verification restarts from, and its roots.
    pub epoch_start: u64,
    pub epoch_start_roots: Option<LedgerHashes>,
    /// Substates read, and of them rows written (balances and vault resources).
    pub substates_read: u64,
    pub vault_balances: u64,
    pub vault_resources: u64,
    /// Parent rows and owner–resource–vault rows written, and records of vaults that no
    /// longer exist (skipped).
    pub parents: u64,
    pub entity_vaults: u64,
    pub gone_vaults: u64,
    pub substates_time: Duration,
    pub ancestry_time: Duration,
    /// Balance versions (the state tree's last write) checked against the receipt at that
    /// version: a real change, moved back to the last real change (the write left the value as
    /// it was), or left as is because no receipt the node keeps could tell.
    pub balance_versions_confirmed: u64,
    pub balance_versions_corrected: u64,
    pub balance_versions_unverifiable: u64,
    pub verify_time: Duration,
    /// Each step of the verification, in order, with what it took and the process's memory
    /// when it ended: to tell which step holds memory on a large ledger.
    pub verify_steps: Vec<VerifyStep>,
    /// Vaults whose place in their creating transaction came from its receipt, and those
    /// whose receipt is pruned (their place stays unknown).
    pub creation_order_known: u64,
    pub creation_order_unknown: u64,
    pub creation_order_time: Duration,
    /// The round the seeded index stands in.
    pub round: Option<RoundInfo>,
    /// Ids held in non-fungible vaults. When each first entered its vault, and in what order, is
    /// read from the receipts: `totals.vault_ids` tells of how many.
    pub nf_ids: u64,
    /// Burned ids (their tombstones in the resources' data), each with its burn version read
    /// from its leaf; and held ids whose vault's resource was not read before them (no
    /// location written; 0 expected, as a node's `TypeInfo` sorts before its ids).
    pub nf_burned: u64,
    pub nf_ids_without_resource: u64,
    /// Location versions (the leaf's last write) checked as the balance versions are: the
    /// receipt deposits the id into its vault or burns it; moved back to the last receipt that
    /// did (found reading receipts back); or left as is (pruned receipts).
    pub location_versions_confirmed: u64,
    pub location_versions_corrected: u64,
    pub location_versions_unverifiable: u64,
    /// Ids in the resources' data (each minted once; burned ones keep their tombstone), and
    /// their mint versions checked as the locations are: the receipt at the leaf's version
    /// creates the entry (its place among that receipt's mints read there); moved back to the
    /// receipt that did; or left at the leaf's, place unknown.
    pub nf_minted: u64,
    pub mint_versions_confirmed: u64,
    pub mint_versions_corrected: u64,
    pub mint_versions_unverifiable: u64,
    /// Data versions (each id's `nf_data` row, at its leaf's version: the same leaf as its
    /// `nf_mint` row) checked in the same passes: the receipt at the leaf writes the id's data;
    /// moved back to the last receipt that did (read back with the mints, which end at the
    /// mint, itself a data write); or left at the leaf's (pruned receipts).
    pub data_versions_confirmed: u64,
    pub data_versions_corrected: u64,
    pub data_versions_unverifiable: u64,
    /// Schemas nodes store, types named by blueprint interfaces, and non-fungible resources'
    /// data types, for reading ids' data as the Gateway does.
    pub schemas: u64,
    pub blueprint_types: u64,
    pub nf_data_types: u64,
    /// Schemas their entity stored in the same transaction as another, their order read from
    /// that receipt.
    pub schema_ties_ordered: u64,
    /// Those whose receipt is pruned or does not name them all: ordered as receipts were seen
    /// to (see `schemas_seed`).
    pub schema_ties_unverifiable: u64,
    /// Key-value stores' entries (each at its leaf's version, first seen there, place
    /// unknown), the stores holding at least one value (a count row at the tip), and the
    /// stores' types.
    pub kv_entries: u64,
    pub kv_counts: u64,
    pub kv_types: u64,
    /// Entry versions (the leaf's last write) checked against the receipts: the receipt at the
    /// leaf's version writes the entry; moved back to the last receipt that did (read back);
    /// or left as is. Keys whose first sighting a receipt's creating write gave (with their
    /// place), and those left at their last write, place unknown.
    pub kv_versions_confirmed: u64,
    pub kv_versions_corrected: u64,
    pub kv_versions_unverifiable: u64,
    pub kv_first_seen_known: u64,
    pub kv_first_seen_unknown: u64,
    /// Global entities' metadata entries, read and dated as the key-value stores' entries are.
    pub metadata: Dated,
    /// Accounts' resource preferences and authorized depositors, read and dated as metadata
    /// is, by their last write: `first_seen_known` counts those whose place among that
    /// transaction's writes a receipt gave.
    pub resource_preferences: Dated,
    pub authorized_depositors: Dated,
    /// Account lockers: entries (an account's claims in a locker), the vaults read from their
    /// stores, and the touches dated (see `lockers_seed`).
    pub locker_entries: u64,
    pub locker_vaults: u64,
    pub locker_touches: u64,
    /// Packages' blueprint order (see `blueprints_seed`): touch rows written; (package,
    /// version) groups whose receipt named every blueprint dated there; blueprints dated at a
    /// version whose receipt does not name them; groups with no receipt.
    pub blueprint_touches: u64,
    pub blueprint_versions_confirmed: u64,
    pub blueprint_keys_unconfirmed: u64,
    pub blueprint_versions_unverifiable: u64,
    /// Packages' code order the same way (see `codes_seed`); and the original codes copied
    /// from the node's state (once per hash), their bytes, and VM types with no original code.
    pub code_touches: u64,
    pub code_versions_confirmed: u64,
    pub code_keys_unconfirmed: u64,
    pub code_versions_unverifiable: u64,
    pub codes_kept: u64,
    pub code_bytes: u64,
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
    /// State-tree leaf lookups (balance versions, creation versions, ids), the tree nodes they
    /// read, and their time (inside the passes' times above).
    pub leaf_lookups: u64,
    pub tree_reads: u64,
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
