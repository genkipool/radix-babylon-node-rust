//! A seed end to end: a small database laid out like the node's, written by a "node" that keeps
//! running, read through the secondary view into a fresh store, then resumed by the pipeline.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::path::Path;
use std::sync::Arc;

use radix_common::crypto::{Hash, hash};
use radix_common::prelude::DatabaseUpdate;
use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::blueprints::consensus_manager::LeaderProposalHistory;
use radix_engine_interface::types::{Emitter, EventTypeIdentifier};
use radix_substate_store_impls::state_tree::put_at_next_version;
use radix_substate_store_impls::state_tree::tree_store::{
    SerializedInMemoryTreeStore, TreeNode, VersionedTreeNode,
};
use radix_substate_store_interface::interface::{
    DatabaseUpdates, DbSortKey, PartitionDatabaseUpdates,
};
use radix_transactions::model::{
    KindedTransactionHashesV2, LedgerTransactionHash, LedgerTransactionHashesV2,
    RoundUpdateTransactionHash,
};
use radix_transactions::model::{LedgerTransaction, RoundUpdateTransactionV1, TransactionPayload};
use radixd_index_store::{
    CREATION_ORDER_UNKNOWN, Rows, Store, StoreError, Table, decode_vault_balance,
    entity_vault_value, nf_location_value, nf_order_key, nf_order_value, vault_balance_value,
    versioned_key,
};
use radixd_indexer::{Pipeline, ledger_round};
use radixd_ledger_types::{
    ApplicationEvent, ByPartition, BySubstate, CommittedTransactionIdentifiersV2, LedgerHashes,
    LedgerStateChanges, LedgerTransactionOutcome, LedgerTransactionReceiptV1, RoundInfo,
    SubstateChangeAction, VersionedCommittedTransactionIdentifiers,
    VersionedLedgerTransactionReceipt,
};
use radixd_state_seed::node_db::{
    ACCOUNT_CHANGES, ANCESTRY, FAMILIES, IDENTIFIERS, NodeDb, RAW_TRANSACTIONS, RECEIPTS,
    SUBINTENTS, SUBSTATES, TREE,
};
use radixd_state_seed::rules::{
    AncestryRecordV1, SeedError, SubstateReference, VersionedAncestryRecord,
};
use radixd_state_seed::{SeedFailure, seed};
use rocksdb::{DB, Options};

mod account_rules;
mod builder;
mod details;
mod kv;
mod layout;
mod lockers;

mod markers;
mod metadata;
mod metadata_builder;
mod metadata_scan;
mod mints;
mod receipts;
mod receipts_scan;
mod schemas;
mod seed;
mod subintents;
mod supply;
mod uptime;
mod vault_ids;
mod verify_rows;

use builder::*;
use metadata_builder::*;

/// The "node": versions 1..=5 (5 is the tip, 3 ends an epoch), one account owning a fungible
/// vault directly and a non-fungible vault through a key-value store.
fn write_node(path: &Path, epoch_end: Option<u64>) -> (DB, World) {
    write_node_with(path, epoch_end, false, &[])
}

/// As [`write_node`]; with `wal_subdir` the log lives in `<db>/wal` (earlier fork builds), and
/// `extra` substates are written too (into the substates and the tree, at version 2).
fn write_node_with(
    path: &Path,
    epoch_end: Option<u64>,
    wal_subdir: bool,
    extra: &[(Vec<u8>, Vec<u8>)],
) -> (DB, World) {
    write_node_full(path, epoch_end, wal_subdir, extra, &History::default())
}

/// Which receipts change the main vault's balance, and the account change index (absent when
/// `None`, as on a node without `db.account_change_index.enable`).
#[derive(Default)]
struct History {
    vault_changed_at: Vec<u64>,
    /// Receipts that change the main vault, but not its balance.
    vault_touched_at: Vec<u64>,
    account_changes: Option<Vec<u64>>,
    /// Receipts below this version are gone, as on a pruned node.
    pruned_below: u64,
    /// Receipts that burn the badge's id #9 (its tombstone is in the substates when any).
    burned_at: Vec<u64>,
    /// Receipts that mint badge ids, in that order (their data entries created).
    minted_at: Vec<(u64, Vec<u64>)>,
    /// Receipts that create metadata entries (entity, key's SBOR), in that order.
    metadata_created_at: Vec<MetadataCreated>,
    /// Receipts that update metadata entries (entity, key's SBOR): writes that create nothing.
    metadata_updated_at: Vec<MetadataCreated>,
    /// Receipts that write the badge's id #1's data again (not a mint).
    data_updated_at: Vec<u64>,
    /// The main vault hangs from a component, not from the account: no change index covers it.
    vault_owned_by_component: bool,
}

fn write_node_full(
    path: &Path,
    epoch_end: Option<u64>,
    wal_subdir: bool,
    extra: &[(Vec<u8>, Vec<u8>)],
    history: &History,
) -> (DB, World) {
    let mut options = Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    if wal_subdir {
        options.set_wal_dir(path.join("wal"));
    }
    let mut families = FAMILIES.to_vec();
    if history.account_changes.is_some() {
        families.push(ACCOUNT_CHANGES);
    }
    let db = DB::open_cf(&options, path, families).unwrap();
    let w = World {
        account: node(EntityType::GlobalAccount, 3),
        vault: node(EntityType::InternalFungibleVault, 7),
        nf_vault: node(EntityType::InternalNonFungibleVault, 8),
        xrd: node(EntityType::GlobalFungibleResourceManager, 1),
        amount: Decimal::try_from("42.25").unwrap(),
    };
    let store = node(EntityType::InternalKeyValueStore, 4);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let cf = |name| db.cf_handle(name).unwrap();
    // Version 2 creates another vault before ours: ours is second in that receipt.
    let other_vault = node(EntityType::InternalFungibleVault, 9);
    for v in 1..=5u64 {
        db.put_cf(cf(IDENTIFIERS), v.to_be_bytes(), identifiers(v))
            .unwrap();
        if v < history.pruned_below {
            continue;
        }
        db.put_cf(cf(RAW_TRANSACTIONS), v.to_be_bytes(), raw_transaction(v))
            .unwrap();
        let created: &[NodeId] = if v == 2 {
            &[other_vault, w.vault, w.nf_vault]
        } else {
            &[]
        };
        let changed: &[NodeId] = if history.vault_changed_at.contains(&v) {
            &[w.vault]
        } else {
            &[]
        };
        let touched: &[NodeId] = if history.vault_touched_at.contains(&v) {
            &[w.vault]
        } else {
            &[]
        };
        let receipt = receipt_changing(
            Some(v) == epoch_end,
            created,
            changed,
            touched,
            history.burned_at.contains(&v).then_some(badge),
            history
                .minted_at
                .iter()
                .find(|(at, _)| *at == v)
                .map(|(_, ids)| (badge, &ids[..])),
            history.data_updated_at.contains(&v).then_some(badge),
        );
        db.put_cf(
            cf(RECEIPTS),
            v.to_be_bytes(),
            creating_metadata(
                receipt,
                &history.metadata_created_at,
                &history.metadata_updated_at,
                v,
            ),
        )
        .unwrap();
    }
    let late = (db_key(&w.vault, 64, &[0]), balance_of(w.amount));
    let mut substates = vec![
        (db_key(&w.vault, 64, &[0]), balance_of(Decimal::ONE)),
        (db_key(&w.vault, 0, &[0]), type_info_naming(w.xrd)),
        (db_key(&other_vault, 0, &[0]), type_info_naming(w.xrd)),
        (db_key(&other_vault, 64, &[0]), balance_of(Decimal::ONE)),
        (db_key(&w.nf_vault, 0, &[0]), type_info_naming(badge)),
        (db_key(&w.nf_vault, 64, &[0]), balance_of(Decimal::from(2))),
        (db_key(&w.account, 0, &[0]), b"not read".to_vec()),
    ];
    for n in NF_IDS {
        let id = id_key(n);
        let sort = [&hash(&id).0[..20], &id[..]].concat();
        substates.push((db_key(&w.nf_vault, 65, &sort), unit()));
    }
    substates.push(live_data(badge));
    if !history.burned_at.is_empty() {
        let id = id_key(9);
        let sort = [&hash(&id).0[..20], &id[..]].concat();
        substates.push((db_key(&badge, 65, &sort), tombstone()));
    }
    substates.extend_from_slice(extra);
    write_tree(&db, &substates, &late);
    for (key, value) in substates.iter().skip(1).chain(std::iter::once(&late)) {
        db.put_cf(cf(SUBSTATES), key, value).unwrap();
    }
    let vault_ancestry = if history.vault_owned_by_component {
        let component = node(EntityType::GlobalGenericComponent, 12);
        ancestry(component, 64, component)
    } else {
        ancestry(w.account, 64, w.account)
    };
    for (child, value) in [
        (w.vault, vault_ancestry),
        (store, ancestry(w.account, 65, w.account)),
        (w.nf_vault, ancestry(store, 64, w.account)),
        (other_vault, ancestry(w.account, 64, w.account)),
    ] {
        db.put_cf(cf(ANCESTRY), child.as_bytes(), value).unwrap();
    }
    for v in history.account_changes.iter().flatten() {
        let key = [w.account.as_bytes(), &v.to_be_bytes()[..]].concat();
        db.put_cf(cf(ACCOUNT_CHANGES), key, []).unwrap();
    }
    db.flush_cf(cf(SUBSTATES)).unwrap();
    (db, w)
}

/// Both ids are in the vault since 2, which their creating receipt confirms.
fn assert_held_ids_located(store: &Store, w: &World, report: &radixd_state_seed::SeedReport) {
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    for n in NF_IDS {
        assert_eq!(
            store.lookup(
                Table::NfLocation,
                &[badge.as_bytes(), &id_key(n)[..]].concat()
            ),
            Ok(Some(nf_location_value(2, Some(w.nf_vault.as_bytes()))))
        );
    }
    assert_eq!(
        (
            report.location_versions_confirmed,
            report.location_versions_corrected,
            report.nf_burned
        ),
        (2, 0, 0)
    );
}

/// A seeded `kv_entry` row: key, version, value, locked.
type KvRow = (Vec<u8>, u64, Option<Vec<u8>>, bool);

/// The rows of `entity` in a table of entries kept per version (key-value or metadata).
fn entry_rows(store: &Store, table: Table, entity: &NodeId) -> Vec<KvRow> {
    store
        .scan_prefix(table, entity.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(k, v)| {
            let (value, locked) = radixd_index_store::decode_kv_entry(&v).unwrap();
            let (key, version) = k[30..].split_at(k.len() - 38);
            (
                key.to_vec(),
                u64::from_be_bytes(version.try_into().unwrap()),
                value.map(<[u8]>::to_vec),
                locked,
            )
        })
        .collect()
}

/// The index seeded from the usual node with `extra` substates too; its folder goes with it.
fn seeded_with(
    extra: &[(Vec<u8>, Vec<u8>)],
) -> (tempfile::TempDir, Store, radixd_state_seed::SeedReport) {
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_with(&dir.path().join("node"), Some(3), false, extra);
    let (store, report) = seed_both_ways(dir.path(), radixd_state_seed::DEFAULT_REWRITE_SCAN);
    (dir, store, report)
}

/// Every verification step is noted, in order, with the memory it ended at (Linux).
fn assert_verify_steps(report: &radixd_state_seed::SeedReport) {
    let steps: Vec<_> = report.verify_steps.iter().map(|s| s.name).collect();
    assert_eq!(
        steps,
        [
            "balance versions",
            "location versions",
            "mint and data versions",
            "key-value versions",
            "lockers",
            "blueprint order",
            "code order",
            "mint order",
            "history base",
            "subintents",
            "receipt totals",
            "transaction markers",
            "holders"
        ]
    );
    if cfg!(target_os = "linux") {
        for step in &report.verify_steps {
            let (rss, peak) = (step.rss_kib.unwrap(), step.peak_kib.unwrap());
            assert!(rss > 0 && rss <= peak, "{step:?}");
        }
    }
}

pub(crate) fn identifiers(version: u64) -> Vec<u8> {
    let ids = CommittedTransactionIdentifiersV2 {
        transaction_hashes: LedgerTransactionHashesV2 {
            ledger_transaction_hash: LedgerTransactionHash(Hash([9; 32])),
            kinded: KindedTransactionHashesV2::RoundUpdateV1 {
                round_update_hash: RoundUpdateTransactionHash(Hash([8; 32])),
            },
        },
        resultant_ledger_hashes: roots(u8::try_from(version).unwrap()),
        proposer_timestamp_ms: 0,
    };
    scrypto_encode(&VersionedCommittedTransactionIdentifiers::from(ids)).unwrap()
}

/// Seeds an index from the node in `dir/node` (into `dir/index`), and a second one that has no
/// memory for the entries its checks wait on, so every one of them waits on disk: both must
/// hold the same rows and report the same counts, and leave nothing in `seed_pending`. Gives
/// the first.
pub(crate) fn seed_both_ways(dir: &Path, rewrite: u64) -> (Store, radixd_state_seed::SeedReport) {
    let mut seeded = [("sec", "index", usize::MAX), ("sec-disk", "index-disk", 0)].map(
        |(sec, index, pending_budget)| {
            let view = NodeDb::open_secondary(&dir.join("node"), &dir.join(sec)).unwrap();
            let store = Store::open(&dir.join(index), true).unwrap();
            let limits = radixd_state_seed::SeedLimits {
                rewrite,
                pending_budget,
                ..radixd_state_seed::SeedLimits::default()
            };
            let report = radixd_state_seed::seed_with_limits(&view, &store, 100, limits).unwrap();
            assert_eq!(store.scan_prefix(Table::SeedPending, &[]).unwrap(), []);
            let rows: Vec<_> = Table::ALL
                .iter()
                .map(|t| store.scan_prefix(*t, &[]).unwrap())
                .collect();
            (store, report, rows)
        },
    );
    let counts = |r: &radixd_state_seed::SeedReport| {
        let mut r = r.clone();
        r.substates_time = std::time::Duration::ZERO;
        r.ancestry_time = std::time::Duration::ZERO;
        r.verify_time = std::time::Duration::ZERO;
        r.creation_order_time = std::time::Duration::ZERO;
        r.leaf_time = std::time::Duration::ZERO;
        r.verify_steps.clear();
        format!("{r:?}")
    };
    let [memory, disk] = &mut seeded;
    assert_eq!(memory.2, disk.2, "the same rows, in memory or on disk");
    assert_eq!(counts(&memory.1), counts(&disk.1));
    let [(store, report, _), _] = seeded;
    (store, report)
}
