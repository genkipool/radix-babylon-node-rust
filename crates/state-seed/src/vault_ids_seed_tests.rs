#![allow(clippy::unwrap_used, reason = "test")]

use super::*;

const VAULT: [u8; 30] = [7; 30];
const OTHER: [u8; 30] = [8; 30];

fn waiting(vault: &[u8; 30], id: u8, version: u64, place: u32) -> SeedRow {
    let key = [&[TAG][..], vault, &[id]].concat();
    (Table::SeedPending, key, first_seen_value(version, place))
}

fn entry(vault: &[u8; 30], id: u8, seen: (u64, u32), held: bool) -> SeedRow {
    let value = nf_entry_value(seen.0, seen.1, held);
    (Table::NfEntry, node_entry_key(vault, &[id]), value)
}

fn store_with(rows: &[SeedRow]) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.seed(rows).unwrap();
    (dir, store)
}

fn pairs(rows: Vec<SeedRow>) -> Vec<(Vec<u8>, Vec<u8>)> {
    rows.into_iter().map(|(_, k, v)| (k, v)).collect()
}

/// However many are read at once, and whatever other maps have waiting on both sides.
#[test]
fn held_ids_take_their_first_entry_and_the_ones_that_left_are_added() {
    for piece in 1..6 {
        let (_dir, store) = store_with(&[
            (Table::SeedPending, vec![TAG - 1; 32], vec![0]),
            (Table::SeedPending, vec![TAG + 1; 32], vec![0]),
            waiting(&VAULT, 1, 4, 1),
            waiting(&VAULT, 2, 4, 0),
            waiting(&VAULT, 3, 6, 0),
            waiting(&OTHER, 1, 9, 2),
            entry(&VAULT, 1, (50, 0x8000_0000), true),
            entry(&VAULT, 3, (6, 0x8000_0001), true),
            entry(&OTHER, 1, (9, 0x8000_0000), true),
            entry(&OTHER, 2, (2, 0x8000_0001), true),
        ]);
        let seen = date_entries(&store, piece).unwrap();
        assert_eq!(seen, VaultIdsSeen { held: 3, left: 1 }, "{piece} at once");
        let expected = [
            entry(&VAULT, 1, (4, 1), true),
            entry(&VAULT, 2, (4, 0), false),
            entry(&VAULT, 3, (6, 0), true),
            entry(&OTHER, 1, (9, 2), true),
            // No receipt told this one: it keeps its leaf's version.
            entry(&OTHER, 2, (2, 0x8000_0001), true),
        ];
        let rows = store.scan_prefix(Table::NfEntry, &[]).unwrap();
        assert_eq!(rows, pairs(expected.to_vec()), "{piece} at once");
        write_id_order(&store).unwrap();
        let order = [
            (&VAULT, 4, 0, 2, false),
            (&VAULT, 4, 1, 1, true),
            (&VAULT, 6, 0, 3, true),
            (&OTHER, 2, 0x8000_0001, 2, true),
            (&OTHER, 9, 2, 1, true),
        ];
        assert_eq!(
            store.scan_prefix(Table::NfOrder, &[]).unwrap(),
            order.map(|(vault, version, place, id, held)| (
                nf_order_key(vault, version, place),
                nf_order_value(held, &[id])
            ))
        );
    }
}

#[test]
fn only_the_rows_of_this_map_are_removed() {
    let other = (Table::SeedPending, vec![TAG + 1; 32], vec![0]);
    let (_dir, store) = store_with(&[waiting(&VAULT, 1, 4, 1), other.clone()]);
    let mut entries = VaultEntries::start(&store).unwrap();
    entries.add(vec![waiting(&VAULT, 2, 5, 0)]).unwrap();
    entries.add(vec![waiting(&VAULT, 2, 3, 0)]).unwrap();
    // The one a seed cut short left is gone.
    assert_eq!(entries.finish().unwrap(), VaultIdsSeen { held: 0, left: 1 });
    let entry = entry(&VAULT, 2, (3, 0), false);
    let rows = store.scan_prefix(Table::NfEntry, &[]).unwrap();
    assert_eq!(rows, pairs(vec![entry]));
    let left = store.scan_prefix(Table::SeedPending, &[]).unwrap();
    assert_eq!(left, pairs(vec![other]));
}

#[test]
fn a_row_that_does_not_read_is_refused() {
    let refused = |result: Result<(), SeedFailure>, table: &str| {
        let failure = format!("{:?}", result.unwrap_err());
        assert!(failure.contains(table), "{failure}");
    };
    let (_dir, store) = store_with(&[(Table::SeedPending, vec![TAG; 40], vec![1])]);
    refused(date_entries(&store, 10).map(|_| ()), "SeedPending");
    let short = (Table::NfEntry, vec![1; 29], nf_entry_value(1, 0, true));
    let bad = (Table::NfEntry, vec![1; 40], vec![1]);
    for row in [short, bad] {
        refused(write_id_order(&store_with(&[row]).1), "NfEntry");
    }
}

#[test]
fn a_field_key_where_an_id_belongs_is_a_receipt_error_naming_its_version() {
    use radix_common::prelude::{EntityType, SubstateKey};
    use radixd_ledger_types::SubstateChangeAction::Create;
    use radixd_ledger_types::test_support::{receipt_with, test_node};
    let vault = test_node(EntityType::InternalNonFungibleVault, 7);
    let new = vec![0x5c, 0];
    let receipt = receipt_with([(vault, 65, SubstateKey::Field(0), Create { new })]);
    let refused = format!("{:?}", id_entries(&receipt, 7));
    assert!(refused.starts_with("Err(Rule(Receipt(\"7: "), "{refused}");
}
