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
    CREATION_ORDER_UNKNOWN, Store, StoreError, Table, decode_vault_balance, entity_vault_value,
    nf_location_value, nf_order_key, nf_order_value, vault_balance_value, vault_history_key,
};
use radixd_indexer::{Pipeline, ledger_round};
use radixd_ledger_types::{
    ApplicationEvent, ByPartition, BySubstate, CommittedTransactionIdentifiersV2, LedgerHashes,
    LedgerStateChanges, LedgerTransactionOutcome, LedgerTransactionReceiptV1, RoundInfo,
    SubstateChangeAction, VersionedCommittedTransactionIdentifiers,
    VersionedLedgerTransactionReceipt,
};
use radixd_state_seed::node_db::{
    ACCOUNT_CHANGES, ANCESTRY, IDENTIFIERS, NodeDb, RAW_TRANSACTIONS, RECEIPTS, SUBSTATES, TREE,
};
use radixd_state_seed::rules::{
    AncestryRecordV1, SeedError, SubstateReference, VersionedAncestryRecord,
};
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

/// A receipt that, besides an optional epoch change, creates the fungible vaults `created` (in
/// that order) and updates the balance of `vaults`.
/// The ids the non-fungible vault holds, in the order its creating receipt lists them.
const NF_IDS: [u64; 2] = [1, 6];

fn id_key(n: u64) -> Vec<u8> {
    scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()
}

/// The badge's data for #1, live (a value, unlocked): not a burn.
fn live_data(badge: NodeId) -> (Vec<u8>, Vec<u8>) {
    let id = id_key(1);
    let sort = [&hash(&id).0[..20], &id[..]].concat();
    let entry = |d, fields| ScryptoValue::Enum {
        discriminator: d,
        fields,
    };
    let live = scrypto_encode(&entry(
        0,
        vec![ScryptoValue::Tuple {
            fields: vec![
                entry(1, vec![ScryptoValue::U8 { value: 1 }]),
                entry(0, vec![]),
            ],
        }],
    ))
    .unwrap();
    (db_key(&badge, 65, &sort), live)
}

/// A burned id's data entry: `V1 { value: None, lock_status: Locked }`, from plain SBOR values.
fn tombstone() -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![unit(0), unit(1)],
        }],
    })
    .unwrap()
}

fn unit() -> Vec<u8> {
    vec![0x5c, 0x21, 0x00]
}

/// `touched` vaults have a field other than their balance changed (field 1, the frozen flag).
fn receipt_changing(
    epoch_change: bool,
    created: &[NodeId],
    vaults: &[NodeId],
    touched: &[NodeId],
    burned: Option<NodeId>,
    minted: Option<(NodeId, &[u64])>,
    updated: Option<NodeId>,
) -> Vec<u8> {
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
    let mut by_node_id = index_map_new();
    for vault in created {
        let mut fields = index_map_new();
        fields.insert(
            SubstateKey::Field(0),
            SubstateChangeAction::Create {
                new: balance_of(Decimal::ONE),
            },
        );
        let mut partitions = index_map_new();
        partitions.insert(PartitionNumber(64), fields);
        // A non-fungible vault is created holding #1 and then #6.
        if vault.entity_type() == Some(EntityType::InternalNonFungibleVault) {
            let mut ids = index_map_new();
            for n in NF_IDS {
                ids.insert(
                    SubstateKey::Map(id_key(n)),
                    SubstateChangeAction::Create { new: unit() },
                );
            }
            partitions.insert(PartitionNumber(65), ids);
        }
        by_node_id.insert(*vault, partitions);
    }
    // A vault created here is changed by its creation already.
    for vault in vaults.iter().filter(|v| !created.contains(v)) {
        let mut fields = index_map_new();
        fields.insert(
            SubstateKey::Field(0),
            SubstateChangeAction::Update {
                new: balance_of(Decimal::ONE),
                previous: balance_of(Decimal::ZERO),
            },
        );
        let mut partitions = index_map_new();
        partitions.insert(PartitionNumber(64), fields);
        by_node_id.insert(*vault, partitions);
    }
    for vault in touched {
        let mut fields = index_map_new();
        fields.insert(
            SubstateKey::Field(1),
            SubstateChangeAction::Update {
                new: unit(),
                previous: unit(),
            },
        );
        let mut partitions = index_map_new();
        partitions.insert(PartitionNumber(64), fields);
        by_node_id.insert(*vault, partitions);
    }
    if let Some(resource) = burned {
        let mut data = index_map_new();
        data.insert(
            SubstateKey::Map(id_key(9)),
            SubstateChangeAction::Update {
                new: tombstone(),
                previous: unit(),
            },
        );
        let mut partitions = index_map_new();
        partitions.insert(PartitionNumber(65), data);
        by_node_id.insert(resource, partitions);
    }
    if let Some((resource, ids)) = minted {
        let data = by_node_id
            .entry(resource)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(65))
            .or_insert_with(index_map_new);
        for n in ids {
            data.insert(
                SubstateKey::Map(id_key(*n)),
                SubstateChangeAction::Create {
                    new: live_data(resource).1,
                },
            );
        }
    }
    // #1's data written again (what is written does not matter to the seed, only that it is).
    if let Some(resource) = updated {
        by_node_id
            .entry(resource)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(65))
            .or_insert_with(index_map_new)
            .insert(
                SubstateKey::Map(id_key(1)),
                SubstateChangeAction::Update {
                    new: live_data(resource).1,
                    previous: live_data(resource).1,
                },
            );
    }
    let receipt = LedgerTransactionReceiptV1 {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate { by_node_id },
        },
        application_events: events,
    };
    scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap()
}

/// A version and the metadata entries (entity, key's SBOR) its receipt creates.
type MetadataCreated = (u64, Vec<(NodeId, Vec<u8>)>);

/// A substate: its key and value as the node stores them.
type Substate = (Vec<u8>, Vec<u8>);

/// `receipt` with the metadata entries `created` lists for `version` created (holding a value,
/// unlocked: what is created does not matter to the seed, only that it is).
fn creating_metadata(receipt: Vec<u8>, created: &[MetadataCreated], version: u64) -> Vec<u8> {
    let Some((_, entries)) = created.iter().find(|(at, _)| *at == version) else {
        return receipt;
    };
    let mut r = radixd_ledger_types::decode_receipt(&receipt).unwrap();
    for (entity, key) in entries {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(*entity)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(2))
            .or_insert_with(index_map_new)
            .insert(
                SubstateKey::Map(key.clone()),
                SubstateChangeAction::Create {
                    new: metadata_entry_bytes(Some("x"), false),
                },
            );
    }
    scrypto_encode(&VersionedLedgerTransactionReceipt::from(r)).unwrap()
}

/// A metadata entry as the engine stores it: `KeyValueEntrySubstate::V1` holding
/// `VersionedMetadataEntry::V1(MetadataValue::String(value))` (`None`: removed), and its lock.
fn metadata_entry_bytes(value: Option<&str>, locked: bool) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = value.map_or(unit(0), |v| ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![ScryptoValue::String { value: v.into() }],
            }],
        }],
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(u8::from(locked))],
        }],
    })
    .unwrap()
}

/// Versions 3 and 4 are round updates (epoch 7, rounds 30 and 31); the rest are not.
fn raw_transaction(version: u64) -> Vec<u8> {
    match version {
        3 | 4 => LedgerTransaction::RoundUpdateV1(Box::new(RoundUpdateTransactionV1 {
            proposer_timestamp_ms: 1_000 * version as i64,
            epoch: Epoch::of(7),
            round: Round::of(27 + version),
            leader_proposal_history: LeaderProposalHistory {
                gap_round_leaders: Vec::new(),
                current_leader: 0,
                is_fallback: false,
            },
        }))
        .to_raw()
        .unwrap()
        .as_slice()
        .to_vec(),
        _ => b"not a round update".to_vec(),
    }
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

fn balance_of(amount: Decimal) -> Vec<u8> {
    scrypto_encode(&BalanceField::V1(BalanceFieldV1 {
        payload: VersionedBalance::V1(amount),
        lock_status: LockStatus::Unlocked,
    }))
    .unwrap()
}

/// A `substates` key split as the tree wants it.
fn tree_key(key: &[u8]) -> (Vec<u8>, u8, Vec<u8>) {
    (key[1..51].to_vec(), key[51], key[52..].to_vec())
}

fn updates(sets: &[(Vec<u8>, Vec<u8>)]) -> DatabaseUpdates {
    let mut out = DatabaseUpdates::default();
    for (key, value) in sets {
        let (node_key, partition, sort) = tree_key(key);
        let node = out.node_updates.entry(node_key).or_default();
        let partition = node.partition_updates.entry(partition).or_insert_with(|| {
            PartitionDatabaseUpdates::Delta {
                substate_updates: index_map_new(),
            }
        });
        if let PartitionDatabaseUpdates::Delta { substate_updates } = partition {
            substate_updates.insert(DbSortKey(sort), DatabaseUpdate::Set(value.clone()));
        }
    }
    out
}

/// The node's state tree for versions 1..=5: every substate is written at version 2, and the
/// main vault's balance again at version 4; a clock substate changes at every version so each
/// version has a root, as on a real ledger.
fn write_tree(db: &DB, substates: &[(Vec<u8>, Vec<u8>)], late: &(Vec<u8>, Vec<u8>)) {
    let tree = SerializedInMemoryTreeStore::new();
    let clock_owner = node(EntityType::GlobalConsensusManager, 6);
    let mut previous = None;
    for v in 1..=5u64 {
        let mut sets = vec![(
            db_key(&clock_owner, 1, &[0]),
            vec![u8::try_from(v).unwrap()],
        )];
        match v {
            2 => sets.extend_from_slice(substates),
            4 => sets.push(late.clone()),
            _ => {}
        }
        put_at_next_version(&tree, previous, &updates(&sets));
        previous = Some(v);
    }
    let cf = db.cf_handle(TREE).unwrap();
    for (key, bytes) in tree.memory().iter() {
        let node: TreeNode = scrypto_decode(bytes).unwrap();
        db.put_cf(
            cf,
            key,
            scrypto_encode(&VersionedTreeNode::from(node)).unwrap(),
        )
        .unwrap();
    }
}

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
    /// Receipts that write the badge's id #1's data again (not a mint).
    data_updated_at: Vec<u64>,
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
    let mut families = vec![
        SUBSTATES,
        ANCESTRY,
        IDENTIFIERS,
        RECEIPTS,
        TREE,
        RAW_TRANSACTIONS,
    ];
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
            creating_metadata(receipt, &history.metadata_created_at, v),
        )
        .unwrap();
    }
    let late = (db_key(&w.vault, 64, &[0]), balance_of(w.amount));
    let mut substates = vec![
        (db_key(&w.vault, 64, &[0]), balance_of(Decimal::ONE)),
        (db_key(&w.vault, 0, &[0]), type_info_naming(w.xrd)),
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
    for (child, value) in [
        (w.vault, ancestry(w.account, 64, w.account)),
        (store, ancestry(w.account, 65, w.account)),
        (w.nf_vault, ancestry(store, 64, w.account)),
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

    let store = Arc::new(Store::open(&dir.path().join("index"), true).unwrap());
    let report = seed(&view, &store, 100).unwrap();
    assert_eq!((report.tip, report.epoch_start), (5, 3));
    assert_eq!(report.epoch_start_roots, Some(roots(3)));
    assert_eq!((report.vault_balances, report.vault_resources), (2, 2));
    assert_eq!((report.parents, report.entity_vaults), (3, 2));
    let round = RoundInfo {
        epoch: 7,
        round: 31,
        proposer_timestamp_ms: 4_000,
    };
    assert_eq!(report.round, Some(round));
    assert_eq!(ledger_round(&store).unwrap(), Some(round));
    assert_verify_steps(&report);
    assert_eq!(
        (report.creation_order_known, report.creation_order_unknown),
        (2, 0)
    );
    // Both ids entered at version 2, #1 before #6: newest first is #6, then #1.
    assert_eq!(
        (
            report.nf_ids,
            report.nf_id_ties_ordered,
            report.nf_id_ties_unknown
        ),
        (2, 2, 0)
    );
    let held: Vec<(Vec<u8>, Vec<u8>)> = store
        .scan_prefix_rev(Table::NfOrder, w.nf_vault.as_bytes(), None, 10)
        .unwrap();
    assert_eq!(
        held,
        vec![
            (
                nf_order_key(w.nf_vault.as_bytes(), 2, 1),
                nf_order_value(true, &id_key(6))
            ),
            (
                nf_order_key(w.nf_vault.as_bytes(), 2, 0),
                nf_order_value(true, &id_key(1))
            ),
        ]
    );
    assert_eq!(
        store.lookup(Table::VaultBalance, w.nf_vault.as_bytes()),
        Ok(Some(vault_balance_value(
            Decimal::from(2).attos().to_le_bytes(),
            2
        )))
    );

    assert_eq!(store.cursor(), Ok(Some(5)));
    // The tree's leaf says 4, but no receipt after the vault's creation at 2 changes its
    // balance (no account change index here): read back from 4, the last real change is 2.
    // The vault was created at version 2, second there.
    assert_eq!(
        store.lookup(Table::VaultBalance, w.vault.as_bytes()),
        Ok(Some(vault_balance_value(w.amount.attos().to_le_bytes(), 2)))
    );
    assert_eq!(report.balance_versions_found_by_scan, 1);
    // The vault's history starts with that balance at that version.
    assert_eq!(
        store.scan_prefix(Table::VaultHistory, w.vault.as_bytes()),
        Ok(vec![(
            vault_history_key(w.vault.as_bytes(), 2),
            w.amount.attos().to_le_bytes().to_vec()
        )])
    );
    let owner_row = [w.account.as_bytes(), w.xrd.as_bytes(), w.vault.as_bytes()].concat();
    assert_eq!(
        store.lookup(Table::EntityVault, &owner_row),
        Ok(Some(entity_vault_value(2, 1)))
    );
    assert!(
        store
            .lookup(Table::VaultResource, w.nf_vault.as_bytes())
            .unwrap()
            .is_some()
    );
    assert_held_ids_located(&store, &w, &report);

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
    let (_primary, _) = write_node_with(&dir.path().join("node"), Some(3), true, &[]);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report = seed(&view, &store, 100).unwrap();
    // Identifiers, receipts and ancestry were never flushed: only the log holds them.
    assert_eq!(
        (report.tip, report.parents, report.entity_vaults),
        (5, 3, 2)
    );
}

#[test]
fn a_view_mixing_moments_is_refused_and_a_gone_vault_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    // A fungible vault with a balance and a resource but no ancestry: not one moment.
    let stray = node(EntityType::InternalFungibleVault, 10);
    let xrd = node(EntityType::GlobalFungibleResourceManager, 1);
    let extra = [
        (db_key(&stray, 64, &[0]), balance_of(Decimal::ONE)),
        (db_key(&stray, 0, &[0]), type_info_naming(xrd)),
    ];
    let (primary, w) = write_node_with(&dir.path().join("node"), Some(3), false, &extra);
    // The record of a fungible vault that no longer exists: skipped.
    let gone = node(EntityType::InternalFungibleVault, 9);
    primary
        .put_cf(
            primary.cf_handle(ANCESTRY).unwrap(),
            gone.as_bytes(),
            ancestry(w.account, 64, w.account),
        )
        .unwrap();
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    assert!(matches!(
        seed(&view, &store, 100),
        Err(SeedFailure::Inconsistent {
            balances: 3,
            owned: 2
        })
    ));
    assert_eq!(store.cursor(), Ok(None));
}

#[test]
fn a_substate_the_tree_does_not_hold_stops_the_seed() {
    let dir = tempfile::tempdir().unwrap();
    let (primary, _) = write_node(&dir.path().join("node"), Some(3));
    // A balance in the substates the tree never saw: the view and the tree disagree.
    let unseen = node(EntityType::InternalFungibleVault, 11);
    primary
        .put_cf(
            primary.cf_handle(SUBSTATES).unwrap(),
            db_key(&unseen, 64, &[0]),
            balance_of(Decimal::ONE),
        )
        .unwrap();
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    assert!(matches!(
        seed(&view, &store, 100),
        Err(SeedFailure::Rule(SeedError::Tree(_)))
    ));
    assert_eq!(store.cursor(), Ok(None));
}

fn seeded_balance_version(history: &History) -> (u64, radixd_state_seed::SeedReport) {
    seeded_balance_version_scanning(history, radixd_state_seed::DEFAULT_REWRITE_SCAN)
}

fn seeded_balance_version_scanning(
    history: &History,
    scan: u64,
) -> (u64, radixd_state_seed::SeedReport) {
    let dir = tempfile::tempdir().unwrap();
    let (_primary, w) = write_node_full(&dir.path().join("node"), Some(3), false, &[], history);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report = radixd_state_seed::seed_with(&view, &store, 100, scan).unwrap();
    let value = store
        .lookup(Table::VaultBalance, w.vault.as_bytes())
        .unwrap()
        .unwrap();
    (decode_vault_balance(&value).unwrap().1, report)
}

#[test]
fn a_leaf_version_the_receipt_confirms_is_kept() {
    let (version, report) = seeded_balance_version(&History {
        vault_changed_at: vec![4],
        vault_touched_at: Vec::new(),
        account_changes: Some(vec![2, 4]),
        pruned_below: 0,
        burned_at: Vec::new(),
        minted_at: Vec::new(),
        metadata_created_at: Vec::new(),
        data_updated_at: Vec::new(),
    });
    assert_eq!(version, 4);
    // The non-fungible vault's count, written when its receipt created it, is confirmed too.
    assert_eq!(report.balance_versions_confirmed, 2);
}

#[test]
fn a_rewrite_without_change_moves_back_to_the_last_real_change() {
    // The tree's leaf says 4 (a rewrite); the receipts say the balance last changed at 2.
    let (version, report) = seeded_balance_version(&History {
        vault_changed_at: vec![2],
        vault_touched_at: Vec::new(),
        account_changes: Some(vec![1, 2, 3]),
        pruned_below: 0,
        burned_at: Vec::new(),
        minted_at: Vec::new(),
        metadata_created_at: Vec::new(),
        data_updated_at: Vec::new(),
    });
    assert_eq!(version, 2);
    assert_eq!(
        (
            report.balance_versions_corrected,
            report.balance_versions_unverifiable
        ),
        (1, 0)
    );
}

#[test]
fn without_an_account_change_index_the_receipts_are_read_back_to_the_last_real_change() {
    // Version 3 changes the vault, but not its balance: it is passed over.
    let history = History {
        vault_changed_at: vec![2],
        vault_touched_at: vec![3],
        account_changes: None,
        pruned_below: 0,
        burned_at: Vec::new(),
        minted_at: Vec::new(),
        metadata_created_at: Vec::new(),
        data_updated_at: Vec::new(),
    };
    let (version, report) = seeded_balance_version(&history);
    assert_eq!(version, 2);
    assert_eq!(
        (
            report.balance_versions_found_by_scan,
            report.balance_versions_unverifiable,
            report.rewrite_scan_versions
        ),
        (1, 0, 2)
    );
    // With no scan allowed, the leaf version stays and is counted.
    let (version, report) = seeded_balance_version_scanning(&history, 0);
    assert_eq!(version, 4);
    assert_eq!(report.balance_versions_unverifiable, 1);
}

#[test]
fn the_scan_stops_at_a_pruned_receipt_and_leaves_the_leaf_version() {
    // The real change at 2 is below the pruned receipts: nothing can tell.
    let (version, report) = seeded_balance_version(&History {
        vault_changed_at: vec![2],
        vault_touched_at: Vec::new(),
        account_changes: None,
        pruned_below: 3,
        burned_at: Vec::new(),
        minted_at: Vec::new(),
        metadata_created_at: Vec::new(),
        data_updated_at: Vec::new(),
    });
    assert_eq!(version, 4);
    // The non-fungible vault, created at the pruned 2, cannot be checked either.
    assert_eq!(
        (
            report.balance_versions_found_by_scan,
            report.balance_versions_unverifiable
        ),
        (0, 2)
    );
}

#[test]
fn a_pruned_creating_receipt_leaves_the_place_unknown_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    let history = History {
        pruned_below: 3,
        ..History::default()
    };
    let (_primary, w) = write_node_full(&dir.path().join("node"), Some(3), false, &[], &history);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report = seed(&view, &store, 100).unwrap();
    let owner_row = [w.account.as_bytes(), w.xrd.as_bytes(), w.vault.as_bytes()].concat();
    assert_eq!(
        store.lookup(Table::EntityVault, &owner_row),
        Ok(Some(entity_vault_value(2, CREATION_ORDER_UNKNOWN)))
    );
    assert_eq!(
        (report.creation_order_known, report.creation_order_unknown),
        (0, 2)
    );
    // The two ids that entered together cannot be ordered: they get places after any known
    // one, in id order, and are counted.
    assert_eq!(
        (
            report.nf_ids,
            report.nf_id_ties_ordered,
            report.nf_id_ties_unknown
        ),
        (2, 0, 2)
    );
    assert_eq!(
        store
            .scan_prefix_rev(Table::NfOrder, w.nf_vault.as_bytes(), None, 10)
            .unwrap()
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>(),
        vec![
            nf_order_key(w.nf_vault.as_bytes(), 2, 0x8000_0001),
            nf_order_key(w.nf_vault.as_bytes(), 2, 0x8000_0000),
        ]
    );
}

#[test]
fn reading_receipts_back_stops_at_the_first_missing_version() {
    let dir = tempfile::tempdir().unwrap();
    let (primary, _) = write_node(&dir.path().join("node"), Some(3));
    // Version 2's receipt is gone, as on a node that lost it: 1 is never reached.
    primary
        .delete_cf(primary.cf_handle(RECEIPTS).unwrap(), 2u64.to_be_bytes())
        .unwrap();
    primary
        .flush_cf(primary.cf_handle(RECEIPTS).unwrap())
        .unwrap();
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let mut seen = Vec::new();
    view.receipts_back(5, |version, _| {
        seen.push(version);
        Ok(false)
    })
    .unwrap();
    assert_eq!(seen, [4, 3]);
    // Stopping when asked.
    let mut seen = Vec::new();
    view.receipts_back(5, |version, _| {
        seen.push(version);
        Ok(true)
    })
    .unwrap();
    assert_eq!(seen, [4]);
}

/// Receipts `0..count` (each its version's bytes), with `missing` taken out.
fn node_with_receipts(dir: &Path, count: u64, missing: Option<u64>) -> NodeDb {
    let (primary, _) = write_node(&dir.join("node"), Some(3));
    let family = primary.cf_handle(RECEIPTS).unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    for version in 0..count {
        if Some(version) != missing {
            batch.put_cf(family, version.to_be_bytes(), version.to_le_bytes());
        }
    }
    if let Some(version) = missing {
        batch.delete_cf(family, version.to_be_bytes());
    }
    primary.write(batch).unwrap();
    primary.flush_cf(family).unwrap();
    NodeDb::open_secondary(&dir.join("node"), &dir.join("sec")).unwrap()
}

/// What a scan hands on, how many receipts it says it read, and how it ended.
type ScanOutcome = (Vec<u64>, Result<u64, String>);

/// A scan's node, `below`, `count`, the version `sink` stops at and the one `map` fails at.
type ScanCase<'a> = (&'a NodeDb, u64, u64, Option<u64>, Option<u64>);

#[test]
fn reading_receipts_back_in_threads_sees_what_one_thread_sees() {
    // More than one window for every thread count below (131 072 versions per thread).
    const COUNT: u64 = 3 * 131_072 + 1_000;
    let dir = tempfile::tempdir().unwrap();
    let full = node_with_receipts(dir.path(), COUNT, None);
    let gap = tempfile::tempdir().unwrap();
    let gapped = node_with_receipts(gap.path(), COUNT, Some(200_123));
    // `map` keeps versions divisible by 7 and fails at `fail`; `sink` stops at `stop`.
    let map = |fail: Option<u64>| {
        move |version: u64, bytes: &[u8]| {
            assert_eq!(bytes, version.to_le_bytes());
            if Some(version) == fail {
                return Err(SeedFailure::NodeLayout(format!("bad {version}")));
            }
            Ok(version.is_multiple_of(7).then_some(version))
        }
    };
    let serial = |view: &NodeDb, below: u64, count: u64, stop: Option<u64>, fail: Option<u64>| {
        let (mut seen, mut read, map) = (Vec::new(), 0u64, map(fail));
        let end = view.receipts_back(below, |version, bytes| {
            read += 1;
            if let Some(v) = map(version, bytes)? {
                seen.push(v);
            }
            Ok(Some(version) == stop || read >= count)
        });
        (seen, end.map(|()| read).map_err(|e| format!("{e:?}")))
    };
    let parallel = |view: &NodeDb,
                    below: u64,
                    count: u64,
                    stop: Option<u64>,
                    fail: Option<u64>,
                    threads: usize|
     -> ScanOutcome {
        let mut seen = Vec::new();
        let end = view
            .receipts()
            .back_parallel(below, count, threads, map(fail), |version, v| {
                assert_eq!(version, v);
                seen.push(v);
                Ok(Some(version) == stop)
            });
        (seen, end.map_err(|e| format!("{e:?}")))
    };
    let cases: [ScanCase<'_>; 8] = [
        (&full, COUNT, u64::MAX, None, None),
        (&full, COUNT, 200_000, None, None),
        (&full, 300_000, u64::MAX, None, None),
        // Stop where `sink` says, though `map` fails further down.
        (&full, COUNT, u64::MAX, Some(150_003), Some(100_000)),
        (&full, COUNT, u64::MAX, None, Some(270_001)),
        (&full, COUNT, u64::MAX, None, Some(0)),
        (&gapped, COUNT, u64::MAX, None, None),
        (&gapped, COUNT, u64::MAX, None, Some(100)),
    ];
    for (i, &(view, below, count, stop, fail)) in cases.iter().enumerate() {
        let (want, want_end) = serial(view, below, count, stop, fail);
        // A stop must hand on what precedes it: versions divisible by 7 are kept.
        for threads in [1, 2, 3, 5, 8] {
            let (got, got_end) = parallel(view, below, count, stop, fail, threads);
            assert_eq!(got_end, want_end, "case {i}, {threads} threads");
            assert!(
                got == want,
                "case {i}, {threads} threads: other versions handed on"
            );
        }
    }
    // The cases end as meant: all read, the cap, a stop, failures and the gap.
    assert_eq!(serial(&full, COUNT, u64::MAX, None, None).1, Ok(COUNT));
    assert_eq!(serial(&full, COUNT, 200_000, None, None).1, Ok(200_000));
    assert_eq!(
        serial(&full, COUNT, u64::MAX, Some(150_003), Some(100_000)).1,
        Ok(COUNT - 150_003)
    );
    assert!(
        serial(&full, COUNT, u64::MAX, None, Some(270_001))
            .1
            .is_err()
    );
    assert_eq!(
        serial(&gapped, COUNT, u64::MAX, None, None).1,
        Ok(COUNT - 200_124)
    );
}

/// The badge's #9 location after a seed whose tombstone leaf is at version 2.
fn seeded_burn(history: &History) -> (Option<Vec<u8>>, radixd_state_seed::SeedReport) {
    let dir = tempfile::tempdir().unwrap();
    let (_primary, _) = write_node_full(&dir.path().join("node"), Some(3), false, &[], history);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let key = [badge.as_bytes(), &id_key(9)[..]].concat();
    (store.lookup(Table::NfLocation, &key).unwrap(), report)
}

#[test]
fn a_burn_is_located_at_its_receipt_or_read_back_to_it() {
    let history = |burned_at: Vec<u64>, pruned_below| History {
        vault_changed_at: Vec::new(),
        vault_touched_at: Vec::new(),
        account_changes: None,
        pruned_below,
        burned_at,
        minted_at: Vec::new(),
        metadata_created_at: Vec::new(),
        data_updated_at: Vec::new(),
    };
    // The leaf (2) is the burn.
    let (location, report) = seeded_burn(&history(vec![2], 0));
    assert_eq!(location, Some(nf_location_value(2, None)));
    assert_eq!(report.nf_burned, 1);
    assert_eq!(report.location_versions_confirmed, 3);
    // The leaf is a rewrite: the burn was at 1, found reading back.
    let (location, report) = seeded_burn(&history(vec![1], 0));
    assert_eq!(location, Some(nf_location_value(1, None)));
    assert_eq!(report.location_versions_corrected, 1);
    // Receipt 1 is pruned: the leaf's version stays, counted.
    let (location, report) = seeded_burn(&history(vec![1], 2));
    assert_eq!(location, Some(nf_location_value(2, None)));
    assert_eq!(
        (
            report.location_versions_corrected,
            report.location_versions_unverifiable
        ),
        (0, 1)
    );
}

/// The badge's ids in mint order after a seed: (version, place, id #, minted so far).
fn seeded_mints(history: &History) -> (Vec<(u64, u32, u64, u64)>, radixd_state_seed::SeedReport) {
    let dir = tempfile::tempdir().unwrap();
    let (_primary, _) = write_node_full(&dir.path().join("node"), Some(3), false, &[], history);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let order: Vec<(u64, u32, u64, u64)> = store
        .scan_prefix(Table::NfMintOrder, badge.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(key, count)| {
            let (_, version, place, id) =
                radixd_index_store::decode_nf_mint_order_key(&key).unwrap();
            let n = [1, 9].into_iter().find(|n| id_key(*n) == id).unwrap();
            (
                version,
                place,
                n,
                u64::from_be_bytes(count.try_into().unwrap()),
            )
        })
        .collect();
    // Every minted id has its data as it stands, at its leaf's version: #1's value, #9 burned.
    let data: Vec<(u64, u64, Option<Vec<u8>>)> = store
        .scan_prefix(Table::NfData, badge.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(key, value)| {
            let rest = &key[30..];
            let (id, version) = rest.split_at(rest.len() - 8);
            let n = [1, 9].into_iter().find(|n| id_key(*n) == id).unwrap();
            let payload = radixd_index_store::decode_nf_data(&value).unwrap();
            (
                n,
                u64::from_be_bytes(version.try_into().unwrap()),
                payload.map(<[u8]>::to_vec),
            )
        })
        .collect();
    // #1's data is dated by its last write: the leaf (2) when that receipt writes it, else the
    // last receipt that did read back (its mint at the latest), else the leaf's, unverified.
    let writes_1 = |v: u64| {
        v >= history.pruned_below
            && (history.data_updated_at.contains(&v)
                || history
                    .minted_at
                    .iter()
                    .any(|(at, ids)| *at == v && ids.contains(&1)))
    };
    let written_1 = (1..=2).rev().find(|v| writes_1(*v)).unwrap_or(2);
    let mut expected = vec![(1, written_1, Some(vec![0x5c, 0x07, 1]))];
    if history.burned_at.contains(&2) {
        expected.push((9, 2, None));
    }
    assert_eq!(data, expected);
    // Every minted id has its nf_mint row, agreeing with its place in the order (an unknown
    // place sorts by the id's hash there).
    for (version, place, n, _) in &order {
        let key = [badge.as_bytes(), &id_key(*n)[..]].concat();
        let row = store.lookup(Table::NfMint, &key).unwrap().unwrap();
        let (minted, known) = radixd_index_store::decode_nf_mint(&row).unwrap();
        let unknown = radixd_index_store::MINT_PLACE_UNKNOWN;
        assert_eq!(
            (
                minted,
                radixd_ingest::storage_order_place(known, unknown, &id_key(*n))
            ),
            (*version, *place)
        );
    }
    (order, report)
}

#[test]
fn a_mint_is_dated_by_its_receipt_or_read_back_to_it_and_counted_in_order() {
    let unknown = radixd_index_store::MINT_PLACE_UNKNOWN;
    let history = |minted_at, burned_at, pruned_below| History {
        pruned_below,
        burned_at,
        minted_at,
        metadata_created_at: Vec::new(),
        ..History::default()
    };
    // #1's leaf (2) is its mint, second of that receipt's.
    let (order, report) = seeded_mints(&history(vec![(2, vec![3, 1])], vec![], 0));
    assert_eq!(order, [(2, 1, 1, 1)]);
    assert_eq!((report.nf_minted, report.mint_versions_confirmed), (1, 1));
    assert_eq!(report.data_versions_confirmed, 1);
    // The leaf is a later write: the mint at 1 is found reading back.
    let (order, report) = seeded_mints(&history(vec![(1, vec![1])], vec![], 0));
    assert_eq!(order, [(1, 0, 1, 1)]);
    assert_eq!(report.mint_versions_corrected, 1);
    // Its data too: the leaf only rewrote it, its last write is the mint.
    assert_eq!(
        (
            report.data_versions_confirmed,
            report.data_versions_corrected
        ),
        (0, 1)
    );
    // Written again at the leaf (2) after its mint at 1: the data is dated there, the mint
    // read back.
    let (order, report) = seeded_mints(&History {
        minted_at: vec![(1, vec![1])],
        data_updated_at: vec![2],
        ..History::default()
    });
    assert_eq!(order, [(1, 0, 1, 1)]);
    assert_eq!(
        (
            report.mint_versions_corrected,
            report.data_versions_confirmed,
            report.data_versions_corrected
        ),
        (1, 1, 0)
    );
    // Receipt 1 is pruned: the leaf's version stays, its place unknown (the order sorts it by
    // its id's hash), counted.
    let (order, report) = seeded_mints(&history(vec![(1, vec![1])], vec![], 2));
    let by_hash = radixd_ingest::storage_order_place(unknown, unknown, &id_key(1));
    assert_eq!(order, [(2, by_hash, 1, 1)]);
    assert_eq!(
        (
            report.mint_versions_corrected,
            report.mint_versions_unverifiable,
            report.data_versions_corrected,
            report.data_versions_unverifiable
        ),
        (0, 1, 0, 1)
    );
    // A burned id stays minted: #9 (its leaf the burn at 2) and #1, both minted at 1.
    let (order, report) = seeded_mints(&history(vec![(1, vec![9, 1])], vec![2], 0));
    assert_eq!(order, [(1, 0, 9, 1), (1, 1, 1, 2)]);
    assert_eq!(
        (
            report.nf_minted,
            report.nf_burned,
            report.mint_versions_corrected
        ),
        (2, 1, 2)
    );
}

/// A key-value entry holding `value`, unlocked.
fn kv_entry(value: ScryptoValue) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![value],
                },
                unit(0),
            ],
        }],
    })
    .unwrap()
}

/// Substates naming a schema and a blueprint type of `package`, and `badge`'s id type and data
/// type (the `ticket` type, local to the schema hashed `[3; 32]`).
fn type_substates(
    package: NodeId,
    badge: NodeId,
    ticket: ScopedTypeId,
    data_type: &GenericSubstitution,
) -> Vec<(Vec<u8>, Vec<u8>)> {
    use radix_engine_interface::blueprints::package::{
        BlueprintDefinition, BlueprintInterface, BlueprintType, BlueprintVersionKey,
        IndexedStateSchema,
    };
    use radix_engine_interface::types::{BlueprintInfo, ObjectInfo, ObjectType, OuterObjectInfo};
    let map_sort = |key: &[u8]| [&hash(key).0[..20], key].concat();
    let schema_hash = SchemaHash(Hash([3; 32]));
    let value_of = |bytes: Vec<u8>| scrypto_decode::<ScryptoValue>(&bytes).unwrap();
    let definition = BlueprintDefinition {
        interface: BlueprintInterface {
            blueprint_type: BlueprintType::Outer,
            is_transient: false,
            generics: vec![],
            feature_set: index_set_new(),
            state: IndexedStateSchema {
                fields: None,
                collections: vec![],
                num_logical_partitions: 0,
            },
            functions: index_map_new(),
            events: index_map_new(),
            types: [("Ticket".to_string(), ticket)].into_iter().collect(),
        },
        function_exports: index_map_new(),
        hook_exports: index_map_new(),
    };
    let info = ObjectInfo {
        blueprint_info: BlueprintInfo {
            blueprint_id: BlueprintId::new(&RESOURCE_PACKAGE, "NonFungibleResourceManager"),
            blueprint_version:
                radix_engine_interface::blueprints::package::BlueprintVersion::default(),
            outer_obj_info: OuterObjectInfo::None,
            features: index_set_new(),
            generic_substitutions: vec![data_type.clone()],
        },
        object_type: ObjectType::Global {
            modules: index_map_new(),
        },
    };
    vec![
        (
            db_key(
                &package,
                1,
                &map_sort(&scrypto_encode(&schema_hash).unwrap()),
            ),
            kv_entry(ScryptoValue::U8 { value: 9 }),
        ),
        (
            db_key(
                &package,
                65,
                &map_sort(&scrypto_encode(&BlueprintVersionKey::new_default("Shop")).unwrap()),
            ),
            kv_entry(ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![value_of(scrypto_encode(&definition).unwrap())],
            }),
        ),
        (
            db_key(&badge, 64, &[0]),
            scrypto_encode(&ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![ScryptoValue::Tuple {
                    fields: vec![
                        ScryptoValue::Enum {
                            discriminator: 0,
                            fields: vec![ScryptoValue::Enum {
                                discriminator: 1,
                                fields: vec![],
                            }],
                        },
                        ScryptoValue::Enum {
                            discriminator: 1,
                            fields: vec![],
                        },
                    ],
                }],
            })
            .unwrap(),
        ),
        (
            db_key(&badge, 0, &[0]),
            scrypto_encode(&ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![value_of(scrypto_encode(&info).unwrap())],
            })
            .unwrap(),
        ),
    ]
}

#[test]
fn schemas_blueprint_types_and_data_types_are_seeded() {
    let package = node(EntityType::GlobalPackage, 4);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let ticket = ScopedTypeId(SchemaHash(Hash([3; 32])), LocalTypeId::SchemaLocalIndex(2));
    let data_type = GenericSubstitution::Local(ticket);
    let extra = type_substates(package, badge, ticket, &data_type);
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(
        &dir.path().join("node"),
        Some(3),
        false,
        &extra,
        &History::default(),
    );
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    assert_eq!(
        (report.schemas, report.blueprint_types, report.nf_data_types),
        (1, 1, 1)
    );
    assert_eq!(
        store.lookup(Table::Schema, &[package.as_bytes(), &[3; 32][..]].concat()),
        Ok(Some(vec![0x5c, 0x07, 9]))
    );
    assert_eq!(
        store.lookup(
            Table::BlueprintType,
            &radixd_index_store::blueprint_type_key(package.as_bytes(), "Shop", "Ticket")
        ),
        Ok(Some(
            [&[3; 32][..], &scrypto_encode(&ticket.1).unwrap()].concat()
        ))
    );
    assert_eq!(
        store.lookup(Table::NfDataType, badge.as_bytes()),
        Ok(Some(scrypto_encode(&data_type).unwrap()))
    );
    assert_eq!(
        store.lookup(Table::NfIdType, badge.as_bytes()),
        Ok(Some(scrypto_encode(&NonFungibleIdType::Integer).unwrap()))
    );
}

/// A key-value entry (`KeyValueEntrySubstate` V1): an optional `u8`, locked or not.
fn kv_entry_bytes(value: Option<u8>, locked: bool) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = value.map_or(unit(0), |v| ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::U8 { value: v }],
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(u8::from(locked))],
        }],
    })
    .unwrap()
}

/// A key-value store's type substitution `n` (a local type of schema `[n; 32]`).
fn kv_sub(n: u8) -> GenericSubstitution {
    GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([n; 32])),
        LocalTypeId::SchemaLocalIndex(usize::from(n)),
    ))
}

/// A key-value store's `TypeInfo`: `KeyValueStore(KeyValueStoreInfo { { key, value, allow
/// ownership } })`.
fn kv_store_info(key: &GenericSubstitution, value: &GenericSubstitution) -> Vec<u8> {
    let value_of = |s: &GenericSubstitution| {
        scrypto_decode::<ScryptoValue>(&scrypto_encode(s).unwrap()).unwrap()
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![ScryptoValue::Tuple {
                fields: vec![
                    value_of(key),
                    value_of(value),
                    ScryptoValue::Bool { value: false },
                ],
            }],
        }],
    })
    .unwrap()
}

/// A seeded `kv_entry` row: key, version, value, locked.
type KvRow = (Vec<u8>, u64, Option<Vec<u8>>, bool);

fn kv_rows(store: &Store, kv: &NodeId) -> Vec<KvRow> {
    store
        .scan_prefix(Table::KvEntry, kv.as_bytes())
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

#[test]
fn key_value_entries_counts_and_types_are_seeded() {
    let kv = node(EntityType::InternalKeyValueStore, 5);
    // Two more stores: one holding two values, one holding none.
    let full = node(EntityType::InternalKeyValueStore, 6);
    let empty = node(EntityType::InternalKeyValueStore, 7);
    let sub = kv_sub;
    let info = kv_store_info(&sub(1), &sub(2));
    let key = |n: u8| scrypto_encode(&n).unwrap();
    let map_sort = |key: &[u8]| [&hash(key).0[..20], key].concat();
    let extra = vec![
        (db_key(&kv, 0, &[0]), info),
        (
            db_key(&kv, 64, &map_sort(&key(1))),
            kv_entry_bytes(Some(9), true),
        ),
        (
            db_key(&kv, 64, &map_sort(&key(2))),
            kv_entry_bytes(None, false),
        ),
        (
            db_key(&full, 64, &map_sort(&key(1))),
            kv_entry_bytes(Some(1), false),
        ),
        (
            db_key(&full, 64, &map_sort(&key(2))),
            kv_entry_bytes(Some(2), false),
        ),
        (
            db_key(&empty, 64, &map_sort(&key(1))),
            kv_entry_bytes(None, false),
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(
        &dir.path().join("node"),
        Some(3),
        false,
        &extra,
        &History::default(),
    );
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    assert_eq!(
        (report.kv_entries, report.kv_counts, report.kv_types),
        (5, 2, 1)
    );
    let entries = kv_rows(&store, &kv);
    let tip = report.tip;
    // The test's tree writes these substates at version 2: their leaves' version.
    let leaf = 2;
    assert_eq!(
        entries,
        [
            (key(1), leaf, Some(vec![0x5c, 0x07, 9]), true),
            (key(2), leaf, None, false),
        ]
    );
    for n in [1, 2] {
        assert_eq!(
            store.lookup(Table::KvKey, &[kv.as_bytes(), &key(n)[..]].concat()),
            Ok(Some(radixd_index_store::nf_mint_value(
                leaf,
                radixd_index_store::MINT_PLACE_UNKNOWN
            )))
        );
    }
    // No receipt creates them: ordered by their hash.
    let unknown = radixd_index_store::MINT_PLACE_UNKNOWN;
    let mut order: Vec<Vec<u8>> = [1, 2]
        .map(|n| {
            radixd_index_store::nf_mint_order_key(
                kv.as_bytes(),
                leaf,
                radixd_ingest::storage_order_place(unknown, unknown, &key(n)),
                &key(n),
            )
        })
        .to_vec();
    order.sort();
    let keys: Vec<Vec<u8>> = store
        .scan_prefix(Table::KvKeyOrder, kv.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(keys, order);
    // One entry holds a value: the count at the tip.
    assert_eq!(
        store.lookup(
            Table::KvCount,
            &[kv.as_bytes(), &tip.to_be_bytes()[..]].concat()
        ),
        Ok(Some(1u64.to_be_bytes().to_vec()))
    );
    let count = |of: &NodeId| store.scan_prefix(Table::KvCount, of.as_bytes()).unwrap();
    assert_eq!(
        count(&full),
        [(
            [full.as_bytes(), &tip.to_be_bytes()[..]].concat(),
            2u64.to_be_bytes().to_vec()
        )]
    );
    assert_eq!(count(&empty), []);
    assert_eq!(
        store.lookup(Table::KvType, kv.as_bytes()),
        Ok(Some(scrypto_encode(&(sub(1), sub(2))).unwrap()))
    );
}

/// The metadata substates the metadata tests seed: the account's "name" (a value) and "gone"
/// (removed, locked), the resource's "symbol", a component's removed "old"; and a vault's
/// partition 2 entry, which is no metadata (internal nodes have no metadata module).
fn metadata_substates() -> (Vec<Substate>, [NodeId; 3]) {
    let account = node(EntityType::GlobalAccount, 3);
    let xrd = node(EntityType::GlobalFungibleResourceManager, 1);
    let component = node(EntityType::GlobalGenericComponent, 11);
    let vault = node(EntityType::InternalFungibleVault, 7);
    let sort = |name: &str| {
        let key = scrypto_encode(name).unwrap();
        [&hash(&key).0[..20], &key[..]].concat()
    };
    let substates = vec![
        (
            db_key(&account, 2, &sort("name")),
            metadata_entry_bytes(Some("Ann"), false),
        ),
        (
            db_key(&account, 2, &sort("gone")),
            metadata_entry_bytes(None, true),
        ),
        (
            db_key(&xrd, 2, &sort("symbol")),
            metadata_entry_bytes(Some("XRD"), true),
        ),
        (
            db_key(&component, 2, &sort("old")),
            metadata_entry_bytes(None, false),
        ),
        (
            db_key(&vault, 2, &sort("x")),
            metadata_entry_bytes(Some("no"), false),
        ),
    ];
    (substates, [account, xrd, component])
}

/// A seeded `metadata_entry` row: key, version, value, locked.
fn metadata_rows(store: &Store, entity: &NodeId) -> Vec<KvRow> {
    store
        .scan_prefix(Table::MetadataEntry, entity.as_bytes())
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

fn seed_metadata(history: &History) -> (Store, radixd_state_seed::SeedReport, tempfile::TempDir) {
    let (extra, _) = metadata_substates();
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(&dir.path().join("node"), Some(3), false, &extra, history);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    // Every family the view opens reports its readers' and memtables' memory.
    let families: Vec<_> = view.reader_memory().iter().map(|f| f.0).collect();
    assert_eq!(
        families.len(),
        6 + usize::from(history.account_changes.is_some())
    );
    (store, report, dir)
}

/// The keys one transaction (at `version`) defines are ordered by their storage hash, not by
/// their known places (as the Gateway lists them).
fn assert_metadata_ordered_by_hash(store: &Store, entity: &NodeId, version: u64, keys: &[Vec<u8>]) {
    let unknown = radixd_index_store::MINT_PLACE_UNKNOWN;
    let order: Vec<Vec<u8>> = store
        .scan_prefix(Table::MetadataKeyOrder, entity.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let mut expected: Vec<Vec<u8>> = keys
        .iter()
        .map(|k| {
            radixd_index_store::nf_mint_order_key(
                entity.as_bytes(),
                version,
                radixd_ingest::storage_order_place(unknown, unknown, k),
                k,
            )
        })
        .collect();
    expected.sort();
    assert_eq!(order, expected);
}

#[test]
fn metadata_entries_and_counts_are_seeded_and_dated_by_their_receipts() {
    let (_, [account, xrd, component]) = metadata_substates();
    let key = |name: &str| scrypto_encode(name).unwrap();
    // The receipt at 2 (the leaves' version) creates the account's two entries, "gone" first.
    let history = History {
        metadata_created_at: vec![(2, vec![(account, key("gone")), (account, key("name"))])],
        ..History::default()
    };
    let (store, report, _dir) = seed_metadata(&history);
    let m = &report.metadata;
    assert_eq!((m.entries, m.counts), (4, 2));
    // The account's two are confirmed with their places; the others have no receipt writing
    // them: read back in vain, left at their leaf, place unknown.
    assert_eq!(
        (
            m.versions_confirmed,
            m.versions_corrected,
            m.versions_unverifiable
        ),
        (2, 0, 2)
    );
    assert_eq!((m.first_seen_known, m.first_seen_unknown), (2, 2));
    let value = |text: &str| {
        Some(
            scrypto_encode(
                &radix_engine_interface::object_modules::metadata::MetadataValue::String(
                    text.into(),
                ),
            )
            .unwrap(),
        )
    };
    let mut account_rows = vec![
        (key("gone"), 2, None, true),
        (key("name"), 2, value("Ann"), false),
    ];
    account_rows.sort();
    assert_eq!(metadata_rows(&store, &account), account_rows);
    assert_eq!(
        metadata_rows(&store, &xrd),
        [(key("symbol"), 2, value("XRD"), true)]
    );
    let first = |entity: &NodeId, name: &str| {
        store
            .lookup(
                Table::MetadataKey,
                &[entity.as_bytes(), &key(name)[..]].concat(),
            )
            .unwrap()
            .and_then(|v| radixd_index_store::decode_nf_mint(&v))
    };
    let unknown = radixd_index_store::MINT_PLACE_UNKNOWN;
    assert_eq!(first(&account, "gone"), Some((2, 0)));
    assert_eq!(first(&account, "name"), Some((2, 1)));
    assert_eq!(first(&xrd, "symbol"), Some((2, unknown)));
    assert_eq!(first(&component, "old"), Some((2, unknown)));
    assert_metadata_ordered_by_hash(&store, &account, 2, &[key("gone"), key("name")]);
    assert_eq!(m.first_seen_at_creation, 0);
    // Counts at the tip: one value each for the account and the resource; none for the
    // component; nothing for the vault.
    let count = |of: &NodeId| {
        store
            .scan_prefix(Table::MetadataCount, of.as_bytes())
            .unwrap()
    };
    let tip = report.tip.to_be_bytes();
    assert_eq!(
        count(&account),
        [(
            [account.as_bytes(), &tip[..]].concat(),
            1u64.to_be_bytes().to_vec()
        )]
    );
    assert_eq!(count(&xrd).len(), 1);
    assert_eq!(count(&component), []);
    let vault = node(EntityType::InternalFungibleVault, 7);
    assert_eq!(metadata_rows(&store, &vault), []);
    assert_eq!(report.metadata.scan_versions, report.kv_scan_versions);
    // The account's `TypeInfo` dates it (its leaf: 2); entities without one are not known.
    assert_eq!(report.global_entities, 1);
    assert_eq!(
        store.lookup(Table::GlobalEntity, account.as_bytes()),
        Ok(Some(2u64.to_be_bytes().to_vec()))
    );
    assert_eq!(store.lookup(Table::GlobalEntity, xrd.as_bytes()), Ok(None));
    assert_eq!(
        store.lookup(Table::GlobalEntity, vault.as_bytes()),
        Ok(None)
    );
}

#[test]
fn the_first_sighting_scan_has_its_own_budget() {
    let (_, [account, _, _]) = metadata_substates();
    let key = |name: &str| scrypto_encode(name).unwrap();
    let history = History {
        metadata_created_at: vec![(2, vec![(account, key("gone")), (account, key("name"))])],
        ..History::default()
    };
    let (extra, _) = metadata_substates();
    let scans = |rewrite: u64, first_sighting: u64| {
        let dir = tempfile::tempdir().unwrap();
        let _node = write_node_full(&dir.path().join("node"), Some(3), false, &extra, &history);
        let view =
            NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
        let store = Store::open(&dir.path().join("index"), true).unwrap();
        let r = radixd_state_seed::seed_with_scans(&view, &store, 100, rewrite, first_sighting, 0)
            .unwrap();
        (
            r.metadata.scan_versions,
            r.kv_scan_versions,
            r.metadata.first_seen_known,
        )
    };
    let default = radixd_state_seed::DEFAULT_REWRITE_SCAN;
    // Entries without a receipt at their leaf are looked for back from it: version 1 here.
    assert_eq!(scans(default, default), (1, 1, 2));
    // No first-sighting scan: none read, whatever the rewrite scan allows; the leaf receipts
    // still date the account's two.
    assert_eq!(scans(default, 0), (0, 0, 2));
    // No rewrite scan: the first sightings are still looked for.
    assert_eq!(scans(0, default), (1, 1, 2));
    // By default the first sightings are looked for in every receipt, whatever the rewrite scan.
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(&dir.path().join("node"), Some(3), false, &extra, &history);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let r = radixd_state_seed::seed_with(&view, &store, 100, 0).unwrap();
    assert_eq!((r.metadata.scan_versions, r.rewrite_scan_versions), (1, 0));
    assert_eq!(radixd_state_seed::DEFAULT_FIRST_SIGHTING_SCAN, u64::MAX);
}

#[test]
fn metadata_whose_receipts_are_gone_is_seeded_at_its_leaf() {
    let (_, [account, _, _]) = metadata_substates();
    let key = |name: &str| scrypto_encode(name).unwrap();
    // The creating receipt at 2 is pruned: nothing can date the entries.
    let history = History {
        metadata_created_at: vec![(2, vec![(account, key("gone")), (account, key("name"))])],
        pruned_below: 3,
        ..History::default()
    };
    let (store, report, _dir) = seed_metadata(&history);
    let m = &report.metadata;
    assert_eq!(m.entries, 4);
    assert_eq!(
        (
            m.versions_confirmed,
            m.versions_unverifiable,
            m.first_seen_unknown
        ),
        (0, 4, 4)
    );
    assert_eq!(
        store
            .lookup(
                Table::MetadataKey,
                &[account.as_bytes(), &key("name")[..]].concat()
            )
            .unwrap()
            .and_then(|v| radixd_index_store::decode_nf_mint(&v)),
        Some((2, radixd_index_store::MINT_PLACE_UNKNOWN))
    );
}

#[test]
fn details_substates_are_seeded_as_stored_at_their_leaf() {
    let component = node(EntityType::GlobalGenericComponent, 11);
    let consensus = node(EntityType::GlobalConsensusManager, 12);
    let rule = scrypto_encode("minter").unwrap();
    let v = |n: u8| scrypto_encode(&n).unwrap();
    let extra = vec![
        (db_key(&component, 64, &[0]), v(1)),
        (db_key(&component, 5, &[0]), v(2)),
        (
            db_key(&component, 6, &[&hash(&rule).0[..20], &rule[..]].concat()),
            v(3),
        ),
        // Not kept: a component's collection, a locker's collection at 64, the consensus
        // manager's fields.
        (db_key(&component, 65, &[0]), v(4)),
        (
            db_key(
                &node(EntityType::GlobalAccountLocker, 13),
                64,
                &[&hash(&rule).0[..20], &rule[..]].concat(),
            ),
            v(6),
        ),
        (db_key(&consensus, 64, &[0]), v(5)),
    ];
    // A package's blueprints: definitions and an auth template, keyed by name and version.
    let package = node(EntityType::GlobalPackage, 14);
    let bp = |n: &str| scrypto_encode(n).unwrap();
    let mut extra = extra;
    for (partition, name) in [(65, "B"), (65, "A"), (68, "B")] {
        let k = bp(name);
        extra.push((
            db_key(&package, partition, &[&hash(&k).0[..20], &k[..]].concat()),
            v(7),
        ));
    }
    // Its code: a VM type and the original code, keyed by the code's hash.
    let code = vec![0xc0, 0xde];
    let code_key = scrypto_encode(&hash(&code)).unwrap();
    let code_sort = [&hash(&code_key).0[..20], &code_key[..]].concat();
    extra.push((db_key(&package, 69, &code_sort), v(8)));
    extra.push((db_key(&package, 70, &code_sort), code_entry(&code)));
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(
        &dir.path().join("node"),
        Some(3),
        false,
        &extra,
        &History::default(),
    );
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    assert_eq!(
        store
            .scan_prefix(Table::PackageCodeTouch, package.as_bytes())
            .unwrap(),
        [(
            radixd_index_store::package_blueprint_touch_key(package.as_bytes(), 2, 0),
            [&hash(&code).0[..], &[0]].concat()
        )]
    );
    assert_eq!(
        store.scan_prefix(Table::PackageCode, &[]).unwrap(),
        [(hash(&code).0.to_vec(), code.clone())]
    );
    assert_eq!(
        (
            report.code_touches,
            report.code_keys_unconfirmed,
            report.codes_kept,
            report.code_bytes,
            report.codes_missing
        ),
        (1, 1, 1, 2, 0)
    );
    let at = |p: u8, k: &[u8]| radixd_index_store::substate_key(component.as_bytes(), p, k, 2);
    assert_eq!(
        store
            .scan_prefix(Table::Substate, component.as_bytes())
            .unwrap(),
        [
            (at(5, &[0]), v(2)),
            (at(6, &rule), v(3)),
            (at(64, &[0]), v(1))
        ]
    );
    assert!(
        store
            .scan_prefix(Table::Substate, consensus.as_bytes())
            .unwrap()
            .is_empty()
    );
    // Their leaf's receipt does not name them (a rewrite): in key order, and counted.
    let touch =
        |place| radixd_index_store::package_blueprint_touch_key(package.as_bytes(), 2, place);
    assert_eq!(
        store
            .scan_prefix(Table::PackageBlueprintTouch, package.as_bytes())
            .unwrap(),
        [(touch(0), bp("A")), (touch(1), bp("B"))]
    );
    assert_eq!(
        (
            report.blueprint_touches,
            report.blueprint_keys_unconfirmed,
            report.blueprint_versions_unverifiable
        ),
        (2, 2, 0)
    );
    assert!(report.details_substates >= 3);
}

/// An original code entry substate holding `code`, as the node stores it.
fn code_entry(code: &[u8]) -> Vec<u8> {
    let e = |d: u8, fields| ScryptoValue::Enum {
        discriminator: d,
        fields,
    };
    let code: ScryptoValue = scrypto_decode(&scrypto_encode(&code.to_vec()).unwrap()).unwrap();
    scrypto_encode(&e(
        0,
        vec![ScryptoValue::Tuple {
            fields: vec![e(1, vec![e(0, vec![code])]), e(1, vec![])],
        }],
    ))
    .unwrap()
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
            "history base"
        ]
    );
    if cfg!(target_os = "linux") {
        for step in &report.verify_steps {
            let (rss, peak) = (step.rss_kib.unwrap(), step.peak_kib.unwrap());
            assert!(rss > 0 && rss <= peak, "{step:?}");
        }
    }
}

#[test]
fn a_view_with_an_index_cache_seeds_the_same_rows() {
    let history = History {
        metadata_created_at: vec![(2, vec![])],
        ..History::default()
    };
    let (extra, _) = metadata_substates();
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(&dir.path().join("node"), Some(3), false, &extra, &history);
    let rows = |cache: Option<usize>, name: &str| {
        let view = NodeDb::open_secondary_with(
            &dir.path().join("node"),
            &dir.path().join(format!("sec-{name}")),
            cache,
        )
        .unwrap();
        let store = Store::open(&dir.path().join(format!("index-{name}")), true).unwrap();
        let report = radixd_state_seed::seed_with(
            &view,
            &store,
            100,
            radixd_state_seed::DEFAULT_REWRITE_SCAN,
        )
        .unwrap();
        let tables: Vec<_> = Table::ALL
            .iter()
            .map(|t| store.scan_prefix(*t, &[]).unwrap())
            .collect();
        (report.metadata, report.global_entities, tables)
    };
    assert_eq!(rows(None, "plain"), rows(Some(1 << 20), "cached"));
}
