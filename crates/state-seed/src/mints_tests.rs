use radixd_index_store::{Rows, Store, Table};

use super::*;

#[test]
fn data_moves_are_applied_a_chunk_at_a_time_and_the_rest_on_flush() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let rows: Vec<_> = (1u8..=3)
        .map(|n| (Table::NfData, vec![n, 0], vec![n]))
        .collect();
    store.seed(&rows).unwrap();
    let at = |n: u8, v: u8| store.lookup(Table::NfData, &[n, v]).unwrap();
    let mut moves = Moves::new(&store, 2);
    moves.push((Table::NfData, vec![1, 0], vec![1, 1])).unwrap();
    assert_eq!(at(1, 1), None, "below a chunk, nothing is written yet");
    moves.push((Table::NfData, vec![2, 0], vec![2, 1])).unwrap();
    assert_eq!((at(1, 1), at(2, 1)), (Some(vec![1]), Some(vec![2])));
    assert_eq!(at(1, 0), None);
    moves.push((Table::NfData, vec![3, 0], vec![3, 1])).unwrap();
    assert_eq!(at(3, 1), None);
    moves.flush().unwrap();
    assert_eq!((at(3, 0), at(3, 1)), (None, Some(vec![3])));
}

#[test]
fn a_field_key_where_an_id_belongs_is_a_receipt_error_naming_its_version() {
    use radix_common::prelude::*;
    use radixd_ledger_types::{
        ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
        LedgerTransactionReceipt, SubstateChangeAction,
    };
    let mut bytes = [7u8; NodeId::LENGTH];
    bytes[0] = EntityType::GlobalNonFungibleResourceManager as u8;
    let resource = NodeId(bytes);
    let mut entries = index_map_new();
    entries.insert(
        SubstateKey::Field(0),
        SubstateChangeAction::Create { new: vec![0x5c, 0] },
    );
    let mut partitions = index_map_new();
    partitions.insert(PartitionNumber(65), entries);
    let mut by_node_id = index_map_new();
    by_node_id.insert(resource, partitions);
    let receipt = LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Failure,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate { by_node_id },
        },
        application_events: vec![],
    };
    let mint = format!("{:?}", mint_events(&receipt, 7));
    assert!(mint.starts_with("Err(Rule(Receipt(\"7: "), "{mint}");
    let data = format!("{:?}", data_events(&receipt, 7));
    assert!(data.starts_with("Err(Rule(Receipt(\"7: "), "{data}");
}

/// Only an older receipt than its leaf dates a mint.
#[test]
fn a_mint_at_its_leafs_version_or_later_dates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let budget = crate::pending::Budget::new(1 << 10);
    let mut mints = Mints {
        pending: Pending::new(&store, &budget, PendingTag::Mint).unwrap(),
        data: Pending::new(&store, &budget, PendingTag::MintData).unwrap(),
        out: Chunked::new(&store),
        moves: Moves::new(&store, 1),
    };
    let key = b"id".to_vec();
    mints.pending.insert(key.clone(), 5).unwrap();
    let mut report = SeedReport::default();
    for (version, corrected) in [(6, 0), (5, 0), (4, 1), (3, 1)] {
        mints
            .apply(version, vec![(key.clone(), 2)], &[], &mut report)
            .unwrap();
        assert_eq!(report.mint_versions_corrected, corrected, "{version}");
    }
    mints.out.flush().unwrap();
    let row = store.lookup(Table::NfMint, &key).unwrap();
    assert_eq!(row, Some(first_seen_value(4, 2)));
}
