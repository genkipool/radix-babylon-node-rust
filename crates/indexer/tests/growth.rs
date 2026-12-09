//! Growth test (plan F2: memory growth): thousands of stretches, each creating new vaults whose
//! links go to the tables, leave the indexer's Rust heap no larger than a bounded cache, however
//! many links the tables hold. (RocksDB's own C++ memory is bounded by its options and measured
//! as RSS in the sync runs.)
#![allow(
    clippy::unwrap_used,
    reason = "a test binary: a failure is the test failing"
)]

use std::sync::Arc;

use radix_common::prelude::*;
use radixd_index_store::Store;
use radixd_indexer::{index_and_commit, store_backed_ancestry};
use radixd_ledger_types::{
    ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    LedgerTransactionReceipt, SubstateChangeAction,
};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

const CACHE: usize = 256;

fn id(kind: EntityType, n: u64) -> NodeId {
    let mut bytes = [0; NodeId::LENGTH];
    bytes[0] = kind as u8;
    bytes[1..9].copy_from_slice(&n.to_be_bytes());
    NodeId(bytes)
}

fn create(r: &mut LedgerTransactionReceipt, at: NodeId, partition: u8, value: Vec<u8>) {
    let mut keys = index_map_new();
    keys.insert(
        SubstateKey::Field(0),
        SubstateChangeAction::Create { new: value },
    );
    r.state_changes
        .substate_level_changes
        .by_node_id
        .entry(at)
        .or_insert_with(index_map_new)
        .insert(PartitionNumber(partition), keys);
}

/// Version `v`: account `v % 50` gets a new vault of one of three resources, with a balance.
fn receipt(v: u64) -> LedgerTransactionReceipt {
    let mut r = LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: vec![],
    };
    let account = id(EntityType::GlobalAccount, v % 50);
    let vault = id(EntityType::InternalFungibleVault, v);
    let resource = id(EntityType::GlobalFungibleResourceManager, v % 3);
    let package = id(EntityType::GlobalPackage, 1);
    let mut balance = vec![0x5c, 0x22, 0x00, 0x01, 0x21, 0x02, 0x22, 0x00, 0x01, 0xa0];
    balance.extend_from_slice(&Decimal::from(v).attos().to_le_bytes());
    balance.extend_from_slice(&[0x22, 0x00, 0x00]);
    // The account's partition 65 so it does not clash with the vault's balance field in 64.
    create(&mut r, account, 65, scrypto_encode(&(Own(vault),)).unwrap());
    create(
        &mut r,
        vault,
        0,
        scrypto_encode(&(Reference(package), Some(Reference(resource)))).unwrap(),
    );
    create(&mut r, vault, 64, balance);
    r
}

fn stretch(first: u64, len: u64) -> Vec<(u64, LedgerTransactionReceipt)> {
    (first..first + len).map(|v| (v, receipt(v))).collect()
}

#[test]
fn the_heap_stays_bounded_while_the_tables_grow() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut ancestry = store_backed_ancestry(store.clone(), CACHE);
    let _profiler = dhat::Profiler::builder().testing().build();
    let mut next = 1;
    // Warm: fill the cache and RocksDB's Rust-side structures.
    for _ in 0..20 {
        index_and_commit(&store, &stretch(next, 100), &mut ancestry).unwrap();
        next += 100;
    }
    let base = dhat::HeapStats::get();
    for _ in 0..300 {
        index_and_commit(&store, &stretch(next, 100), &mut ancestry).unwrap();
        next += 100;
    }
    let after = dhat::HeapStats::get();
    let (pending, cached) = ancestry.held();
    assert_eq!(pending, 0);
    assert!(cached <= 2 * CACHE);
    // 30 000 new vaults (60 000 links) went to the tables; the heap may differ only by what a
    // bounded cache holds (two maps of at most CACHE entries, each well under 256 bytes).
    let budget = 2 * CACHE * 256;
    eprintln!(
        "{} versions, {} links written; heap {} -> {} bytes ({} blocks -> {}); cache {cached}",
        next - 1,
        2 * (next - 1),
        base.curr_bytes,
        after.curr_bytes,
        base.curr_blocks,
        after.curr_blocks
    );
    dhat::assert!(after.curr_bytes <= base.curr_bytes + budget);
    drop(_profiler);
    // The path was really exercised: every vault reached the tables with its owner.
    let vaults = store
        .scan_prefix(radixd_index_store::Table::EntityVault, b"")
        .unwrap()
        .len();
    let touched = store
        .scan_prefix(radixd_index_store::Table::EntityTx, b"")
        .unwrap()
        .len();
    assert_eq!(vaults as u64, next - 1);
    assert_eq!(touched as u64, next - 1);
}
