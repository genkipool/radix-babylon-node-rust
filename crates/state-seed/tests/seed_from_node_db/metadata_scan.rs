//! Metadata entries dated by receipts read back past their leaf, and the errors found there.

use super::*;
use crate::metadata::{metadata_rows, metadata_substates, seed_metadata};
use radixd_index_store::Rows;

#[test]
fn entries_created_before_their_leaf_are_read_back_to_their_creation() {
    let (_, [account, xrd, component]) = metadata_substates();
    let key = |name: &str| scrypto_encode(name).unwrap();
    // The resource's and the component's entries are created at 1; the receipt at their leaf
    // (2) does not write them: the scan back finds their creation and moves them there.
    let history = History {
        metadata_created_at: vec![
            (1, vec![(xrd, key("symbol")), (component, key("old"))]),
            (2, vec![(account, key("gone")), (account, key("name"))]),
        ],
        ..History::default()
    };
    let (store, report, _dir) = seed_metadata(&history);
    let m = &report.metadata;
    assert_eq!(
        (
            m.versions_confirmed,
            m.versions_corrected,
            m.versions_unverifiable
        ),
        (2, 2, 0)
    );
    assert_eq!((m.first_seen_known, m.first_seen_unknown), (4, 0));
    assert_eq!(m.scan_versions, 1);
    let first = |entity: &NodeId, name: &str| {
        store
            .lookup(
                Table::MetadataKey,
                &[entity.as_bytes(), &key(name)[..]].concat(),
            )
            .unwrap()
            .and_then(|v| radixd_index_store::decode_first_seen(&v))
    };
    assert_eq!(first(&xrd, "symbol"), Some((1, 0)));
    assert_eq!(first(&component, "old"), Some((1, 1)));
    assert_eq!(first(&account, "name"), Some((2, 1)));
    let version_of = |entity: &NodeId| -> Vec<u64> {
        metadata_rows(&store, entity).iter().map(|r| r.1).collect()
    };
    assert_eq!(version_of(&xrd), [1]);
    assert_eq!(version_of(&account), [2, 2]);
}

#[test]
fn a_receipt_read_back_that_writes_entries_no_longer_live_closes_only_the_pending_ones() {
    let (_, [account, _, _]) = metadata_substates();
    let key = |name: &str| scrypto_encode(name).unwrap();
    // Receipt 1 also creates "ghost", an entry no longer live: writing it closes nothing.
    let mut history = history_with_name_open();
    history.metadata_created_at[0]
        .1
        .insert(0, (account, key("ghost")));
    let (store, report, _dir) = seed_metadata(&history);
    assert_eq!(report.metadata.scan_versions, 1);
    let first = store
        .lookup(
            Table::MetadataKey,
            &[account.as_bytes(), &key("name")[..]].concat(),
        )
        .unwrap()
        .and_then(|v| radixd_index_store::decode_first_seen(&v));
    assert_eq!(first, Some((1, 1)));
    let name = metadata_rows(&store, &account)
        .into_iter()
        .find(|r| r.0 == key("name"))
        .unwrap();
    assert_eq!(name.1, 2);
}

/// Only the account's "name" left open at its leaf (2), updated there; receipt 1 creates it.
fn history_with_name_open() -> History {
    let (_, [account, xrd, component]) = metadata_substates();
    let key = |name: &str| scrypto_encode(name).unwrap();
    History {
        metadata_created_at: vec![
            (1, vec![(account, key("name"))]),
            (
                2,
                vec![
                    (account, key("gone")),
                    (xrd, key("symbol")),
                    (component, key("old")),
                ],
            ),
        ],
        metadata_updated_at: vec![(2, vec![(account, key("name"))])],
        ..History::default()
    }
}

#[test]
fn a_receipt_read_back_whose_metadata_write_does_not_decode_stops_the_seed() {
    let (extra, [account, _, _]) = metadata_substates();
    let history = history_with_name_open();
    assert_eq!(
        receipts::seed_result_edited(&history, &extra, &[], |_| {}),
        "Ok(())"
    );
    // Receipt 1 decodes, but the value it creates for "name" is no metadata entry.
    let found = receipts::seed_result_edited(&history, &extra, &[], |primary| {
        let receipts = primary.cf_handle(RECEIPTS).unwrap();
        let bytes = primary
            .get_cf(receipts, 1u64.to_be_bytes())
            .unwrap()
            .unwrap();
        let mut r = radixd_ledger_types::decode_receipt(&bytes).unwrap();
        r.state_changes
            .substate_level_changes
            .by_node_id
            .get_mut(&account)
            .unwrap()
            .get_mut(&PartitionNumber(2))
            .unwrap()
            .insert(
                SubstateKey::Map(scrypto_encode("name").unwrap()),
                SubstateChangeAction::Create { new: vec![0xff] },
            );
        let edited = scrypto_encode(&VersionedLedgerTransactionReceipt::from(r)).unwrap();
        primary
            .put_cf(receipts, 1u64.to_be_bytes(), edited)
            .unwrap();
    });
    assert!(found.starts_with("Err(Rule(Receipt(\"1: "), "{found}");
}

#[test]
fn a_malformed_global_entity_row_left_in_the_index_stops_the_dating_at_creation() {
    let (extra, [_, xrd, _]) = metadata_substates();
    // The resource's "symbol" has no creation in any receipt, so it is looked for in the
    // receipt that created the resource: its `global_entity` row, here one a seed cut short
    // left malformed (the seed writes none for an entity without a `TypeInfo`).
    let left = [(Table::GlobalEntity, xrd.as_bytes().to_vec(), vec![1, 2])];
    let history = History::default();
    assert_eq!(
        receipts::seed_result_of(&history, &extra, None, &[]),
        "Ok(())"
    );
    let found = receipts::seed_result_of(&history, &extra, None, &left);
    assert!(found.contains("a malformed global_entity value"), "{found}");
}

#[test]
fn a_receipt_read_back_for_a_first_sighting_that_does_not_decode_stops_the_seed() {
    let (extra, [account, _, _]) = metadata_substates();
    let key = |name: &str| scrypto_encode(name).unwrap();
    // The account's "name" is created at 1, which creates no entity, and the badge's ids are
    // minted at their leaf (2): only the scan back from the leaf reads that receipt.
    let history = History {
        metadata_created_at: vec![
            (1, vec![(account, key("name"))]),
            (2, vec![(account, key("gone"))]),
        ],
        minted_at: vec![(2, NF_IDS.to_vec())],
        ..History::default()
    };
    assert_eq!(
        receipts::seed_result_of(&history, &extra, None, &[]),
        "Ok(())"
    );
    let found = receipts::seed_result_of(&history, &extra, Some(1), &[]);
    assert!(found.starts_with("Err(Rule(Receipt(\"1: "), "{found}");
}
