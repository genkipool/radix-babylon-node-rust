//! A seed end to end: a small database laid out like the node's, written by a "node" that keeps
//! running, read through the secondary view into a fresh store, then resumed by the pipeline.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::path::Path;
use std::rc::Rc;

use radix_common::crypto::{Hash, hash};
use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::{Emitter, EventTypeIdentifier};
use radix_transactions::model::{
    KindedTransactionHashesV2, LedgerTransactionHash, LedgerTransactionHashesV2,
    RoundUpdateTransactionHash,
};
use radixd_index_store::{Store, StoreError, Table};
use radixd_indexer::Pipeline;
use radixd_ledger_types::{
    ApplicationEvent, ByPartition, BySubstate, CommittedTransactionIdentifiersV2, LedgerHashes,
    LedgerStateChanges, LedgerTransactionOutcome, LedgerTransactionReceiptV1,
    VersionedCommittedTransactionIdentifiers, VersionedLedgerTransactionReceipt,
};
use radixd_state_seed::node_db::{ANCESTRY, IDENTIFIERS, NodeDb, RECEIPTS, SUBSTATES};
use radixd_state_seed::rules::{AncestryRecordV1, SubstateReference, VersionedAncestryRecord};
use radixd_state_seed::{SeedFailure, seed};
use rocksdb::{DB, Options};

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut id = [n; NodeId::LENGTH];
    id[0] = kind as u8;
    NodeId(id)
}

fn db_key(node: &NodeId, partition: u8, sort: &[u8]) -> Vec<u8> {
    let prefix = &hash(node.as_bytes()).0[..20];
    [&[50u8][..], prefix, node.as_bytes(), &[partition], sort].concat()
}

fn roots(n: u8) -> LedgerHashes {
    LedgerHashes {
        state_root: Hash([n; 32]),
        transaction_root: Hash([n + 1; 32]),
        receipt_root: Hash([n + 2; 32]),
    }
}

fn receipt(epoch_change: bool) -> Vec<u8> {
    let events = if epoch_change {
        vec![ApplicationEvent {
            type_id: EventTypeIdentifier(
                Emitter::Method(CONSENSUS_MANAGER.into_node_id(), ModuleId::Main),
                "EpochChangeEvent".into(),
            ),
            data: Vec::new(),
        }]
    } else {
        Vec::new()
    };
    let receipt = LedgerTransactionReceiptV1 {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: events,
    };
    scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap()
}

fn identifiers(version: u64) -> Vec<u8> {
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

fn ancestry(parent: NodeId, partition: u8, root: NodeId) -> Vec<u8> {
    let record = AncestryRecordV1 {
        parent: SubstateReference(parent, PartitionNumber(partition), SubstateKey::Field(0)),
        root: SubstateReference(root, PartitionNumber(5), SubstateKey::Field(0)),
    };
    scrypto_encode(&VersionedAncestryRecord::from(record)).unwrap()
}

#[derive(ScryptoSbor)]
enum BalanceField {
    V1(BalanceFieldV1),
}
#[derive(ScryptoSbor)]
struct BalanceFieldV1 {
    payload: VersionedBalance,
    lock_status: LockStatus,
}
#[derive(ScryptoSbor)]
enum VersionedBalance {
    V1(Decimal),
}
#[derive(ScryptoSbor)]
enum LockStatus {
    Unlocked,
}

fn type_info_naming(resource: NodeId) -> Vec<u8> {
    scrypto_encode(&ScryptoValue::Tuple {
        fields: vec![ScryptoValue::Custom {
            value: ScryptoCustomValue::Reference(Reference(resource)),
        }],
    })
    .unwrap()
}

struct World {
    account: NodeId,
    vault: NodeId,
    nf_vault: NodeId,
    xrd: NodeId,
    amount: Decimal,
}

/// The "node": versions 1..=5 (5 is the tip, 3 ends an epoch), one account owning a fungible
/// vault directly and a non-fungible vault through a key-value store.
fn write_node(path: &Path, epoch_end: Option<u64>) -> (DB, World) {
    write_node_with(path, epoch_end, false)
}

/// As [`write_node`]; with `wal_subdir` the log lives in `<db>/wal` (earlier fork builds).
fn write_node_with(path: &Path, epoch_end: Option<u64>, wal_subdir: bool) -> (DB, World) {
    let mut options = Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    if wal_subdir {
        options.set_wal_dir(path.join("wal"));
    }
    let db = DB::open_cf(&options, path, [SUBSTATES, ANCESTRY, IDENTIFIERS, RECEIPTS]).unwrap();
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
    for v in 1..=5u64 {
        db.put_cf(cf(IDENTIFIERS), v.to_be_bytes(), identifiers(v))
            .unwrap();
        db.put_cf(cf(RECEIPTS), v.to_be_bytes(), receipt(Some(v) == epoch_end))
            .unwrap();
    }
    let balance = scrypto_encode(&BalanceField::V1(BalanceFieldV1 {
        payload: VersionedBalance::V1(w.amount),
        lock_status: LockStatus::Unlocked,
    }))
    .unwrap();
    for (key, value) in [
        (db_key(&w.vault, 64, &[0]), balance),
        (db_key(&w.vault, 0, &[0]), type_info_naming(w.xrd)),
        (db_key(&w.nf_vault, 0, &[0]), type_info_naming(badge)),
        (db_key(&w.account, 0, &[0]), b"not read".to_vec()),
    ] {
        db.put_cf(cf(SUBSTATES), key, value).unwrap();
    }
    for (child, value) in [
        (w.vault, ancestry(w.account, 64, w.account)),
        (store, ancestry(w.account, 65, w.account)),
        (w.nf_vault, ancestry(store, 64, w.account)),
    ] {
        db.put_cf(cf(ANCESTRY), child.as_bytes(), value).unwrap();
    }
    db.flush_cf(cf(SUBSTATES)).unwrap();
    (db, w)
}

#[test]
fn a_seed_reads_a_fixed_view_and_the_pipeline_resumes_at_the_epoch_start() {
    let dir = tempfile::tempdir().unwrap();
    let (primary, w) = write_node(&dir.path().join("node"), Some(3));
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    // The node keeps committing after the view was opened: the seed must not see it.
    primary
        .put_cf(
            primary.cf_handle(IDENTIFIERS).unwrap(),
            6u64.to_be_bytes(),
            identifiers(6),
        )
        .unwrap();

    let store = Rc::new(Store::open(&dir.path().join("index"), true).unwrap());
    let report = seed(&view, &store, 100).unwrap();
    assert_eq!((report.tip, report.epoch_start), (5, 3));
    assert_eq!(report.epoch_start_roots, Some(roots(3)));
    assert_eq!((report.vault_balances, report.vault_resources), (1, 2));
    assert_eq!((report.parents, report.entity_vaults), (3, 1));

    assert_eq!(store.cursor(), Ok(Some(5)));
    assert_eq!(
        store.lookup(Table::VaultBalance, w.vault.as_bytes()),
        Ok(Some(w.amount.attos().to_le_bytes().to_vec()))
    );
    let owner_row = [w.account.as_bytes(), w.xrd.as_bytes(), w.vault.as_bytes()].concat();
    assert_eq!(
        store.lookup(Table::EntityVault, &owner_row),
        Ok(Some(Vec::new()))
    );
    assert!(
        store
            .lookup(Table::VaultResource, w.nf_vault.as_bytes())
            .unwrap()
            .is_some()
    );

    let pipeline = Pipeline::resume(store.clone(), 16).unwrap();
    assert_eq!(pipeline.wanted_from(), 4);

    // A store already following the ledger is never seeded over.
    assert!(matches!(
        seed(&view, &store, 100),
        Err(SeedFailure::Store(StoreError::AlreadyFollowing {
            cursor: 5
        }))
    ));
}

#[test]
fn no_epoch_end_in_reach_is_refused_before_any_write() {
    let dir = tempfile::tempdir().unwrap();
    let (_primary, _) = write_node(&dir.path().join("node"), Some(1));
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    assert!(matches!(
        seed(&view, &store, 2),
        Err(SeedFailure::NoEpochStart { tip: 5, .. })
    ));
    assert_eq!(store.cursor(), Ok(None));
    assert_eq!(store.scan_prefix(Table::VaultBalance, b""), Ok(Vec::new()));
}

#[test]
fn the_log_in_a_wal_subdirectory_is_read_so_unflushed_commits_are_seen() {
    let dir = tempfile::tempdir().unwrap();
    let (_primary, _) = write_node_with(&dir.path().join("node"), Some(3), true);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report = seed(&view, &store, 100).unwrap();
    // Identifiers, receipts and ancestry were never flushed: only the log holds them.
    assert_eq!(
        (report.tip, report.parents, report.entity_vaults),
        (5, 3, 1)
    );
}

#[test]
fn a_view_mixing_moments_is_refused_and_a_gone_vault_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let (primary, w) = write_node(&dir.path().join("node"), Some(3));
    let cf = |name| primary.cf_handle(name).unwrap();
    // The record of a fungible vault that no longer exists: skipped.
    let gone = node(EntityType::InternalFungibleVault, 9);
    primary
        .put_cf(
            cf(ANCESTRY),
            gone.as_bytes(),
            ancestry(w.account, 64, w.account),
        )
        .unwrap();
    // A fungible vault with a balance and a resource but no ancestry: not one moment.
    let stray = node(EntityType::InternalFungibleVault, 10);
    let balance = scrypto_encode(&BalanceField::V1(BalanceFieldV1 {
        payload: VersionedBalance::V1(w.amount),
        lock_status: LockStatus::Unlocked,
    }))
    .unwrap();
    primary
        .put_cf(cf(SUBSTATES), db_key(&stray, 64, &[0]), balance)
        .unwrap();
    primary
        .put_cf(
            cf(SUBSTATES),
            db_key(&stray, 0, &[0]),
            type_info_naming(w.xrd),
        )
        .unwrap();
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    assert!(matches!(
        seed(&view, &store, 100),
        Err(SeedFailure::Inconsistent {
            balances: 2,
            owned: 1
        })
    ));
    assert_eq!(store.cursor(), Ok(None));
}
