use super::*;
use radixd_index_store::Rows;

fn seeded_balance_version(history: &History) -> (u64, radixd_state_seed::SeedReport) {
    seeded_balance_version_scanning(history, radixd_state_seed::DEFAULT_REWRITE_SCAN)
}

fn seeded_balance_version_scanning(
    history: &History,
    scan: u64,
) -> (u64, radixd_state_seed::SeedReport) {
    let dir = tempfile::tempdir().unwrap();
    let (_primary, w) = write_node_full(&dir.path().join("node"), Some(3), false, &[], history);
    let (store, report) = seed_both_ways(dir.path(), scan);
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
        metadata_updated_at: Vec::new(),
        data_updated_at: Vec::new(),
        vault_owned_by_component: false,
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
        metadata_updated_at: Vec::new(),
        data_updated_at: Vec::new(),
        vault_owned_by_component: false,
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
fn a_change_index_pointing_at_a_pruned_receipt_leaves_the_leaf_version() {
    // The index lists 3 (no change) then 2, whose receipt is pruned: nothing can tell, and the
    // scan stops at the same pruned receipt.
    let (version, report) = seeded_balance_version(&History {
        vault_changed_at: vec![2],
        vault_touched_at: Vec::new(),
        account_changes: Some(vec![1, 2, 3]),
        pruned_below: 3,
        burned_at: Vec::new(),
        minted_at: Vec::new(),
        metadata_created_at: Vec::new(),
        metadata_updated_at: Vec::new(),
        data_updated_at: Vec::new(),
        vault_owned_by_component: false,
    });
    assert_eq!(version, 4);
    assert_eq!(
        (
            report.balance_versions_corrected,
            report.balance_versions_found_by_scan
        ),
        (0, 0)
    );
}

#[test]
fn a_receipt_missing_between_the_leaf_and_the_change_stops_the_walk() {
    // Simulated: receipt 3 alone is gone (pruning only takes the oldest). The index lists 3
    // then 2; what 3 held cannot be told, so 2 is not taken and the leaf version stays.
    let history = History {
        vault_changed_at: vec![2],
        vault_touched_at: Vec::new(),
        account_changes: Some(vec![1, 2, 3]),
        pruned_below: 0,
        burned_at: Vec::new(),
        minted_at: Vec::new(),
        metadata_created_at: Vec::new(),
        metadata_updated_at: Vec::new(),
        data_updated_at: Vec::new(),
        vault_owned_by_component: false,
    };
    let dir = tempfile::tempdir().unwrap();
    let (primary, w) = write_node_full(&dir.path().join("node"), Some(4), false, &[], &history);
    let receipts = primary.cf_handle(RECEIPTS).unwrap();
    primary.delete_cf(receipts, 3u64.to_be_bytes()).unwrap();
    primary.flush_cf(receipts).unwrap();
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report = radixd_state_seed::seed_with(&view, &store, 100, 10).unwrap();
    let value = store
        .lookup(Table::VaultBalance, w.vault.as_bytes())
        .unwrap()
        .unwrap();
    assert_eq!(decode_vault_balance(&value).unwrap().1, 4);
    assert_eq!(report.balance_versions_corrected, 0);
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
        metadata_updated_at: Vec::new(),
        data_updated_at: Vec::new(),
        vault_owned_by_component: false,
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
        metadata_updated_at: Vec::new(),
        data_updated_at: Vec::new(),
        vault_owned_by_component: false,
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
fn a_rewritten_vault_no_account_owns_is_read_back_past_the_change_index() {
    // The index lists the account's changes, but the vault hangs from a component: the
    // receipts are read back instead, passing over 3 (a change, not to the balance).
    let history = History {
        vault_changed_at: vec![2],
        vault_touched_at: vec![3],
        account_changes: Some(vec![1, 2, 3]),
        vault_owned_by_component: true,
        ..History::default()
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
}

/// The seed of the usual node, with the receipt at `corrupt` (if any) overwritten by bytes that
/// are not a receipt and `leftover` rows already in the index (a seed cut short).
fn seed_result(corrupt: Option<u64>, leftover: &[(Table, Vec<u8>, Vec<u8>)]) -> String {
    let history = History {
        vault_changed_at: vec![2],
        account_changes: Some(vec![1, 2, 3]),
        ..History::default()
    };
    seed_result_of(&history, &[], corrupt, leftover)
}

/// [`seed_result`] for a node with `history` and the `extra` substates.
pub(crate) fn seed_result_of(
    history: &History,
    extra: &[Substate],
    corrupt: Option<u64>,
    leftover: &[(Table, Vec<u8>, Vec<u8>)],
) -> String {
    seed_result_edited(history, extra, leftover, |primary| {
        if let Some(v) = corrupt {
            let receipts = primary.cf_handle(RECEIPTS).unwrap();
            primary
                .put_cf(receipts, v.to_be_bytes(), [0xff, 1, 2])
                .unwrap();
        }
    })
}

/// [`seed_result_of`] with the node's database changed by `edit` before the seed reads it.
pub(crate) fn seed_result_edited(
    history: &History,
    extra: &[Substate],
    leftover: &[(Table, Vec<u8>, Vec<u8>)],
    edit: impl FnOnce(&DB),
) -> String {
    let dir = tempfile::tempdir().unwrap();
    let (primary, _w) = write_node_full(&dir.path().join("node"), Some(3), false, extra, history);
    edit(&primary);
    drop(primary);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    store.seed(leftover).unwrap();
    format!(
        "{:?}",
        radixd_state_seed::seed_with(&view, &store, 100, 100).map(|_| ())
    )
}

#[test]
fn a_receipt_that_does_not_decode_stops_the_seed_naming_its_version() {
    assert_eq!(seed_result(None, &[]), "Ok(())");
    // Read to date the vault's balance: a receipt error naming the version.
    let at_two = seed_result(Some(2), &[]);
    assert!(at_two.starts_with("Err(Rule(Receipt(\"2: "), "{at_two}");
    // Read back past the leaf for a burn whose leaf (2) is a rewrite.
    let burned = History {
        burned_at: vec![1],
        ..History::default()
    };
    assert_eq!(seed_result_of(&burned, &[], None, &[]), "Ok(())");
    let found = seed_result_of(&burned, &[], Some(1), &[]);
    assert!(found.starts_with("Err(Rule(Receipt(\"1: "), "{found}");
    // Read first while looking for the epoch start, from the tip down.
    for v in 3..=5 {
        let found = seed_result(Some(v), &[]);
        assert!(
            found.starts_with("Err(Rule(Epoch(\"Receipt("),
            "{v}: {found}"
        );
    }
}

#[test]
fn malformed_rows_left_in_the_index_are_refused_not_dated() {
    let vault = node(EntityType::InternalFungibleVault, 50)
        .as_bytes()
        .to_vec();
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 51)
        .as_bytes()
        .to_vec();
    let id = [resource.clone(), id_key(1)].concat();
    let cases = [
        (
            Table::VaultBalance,
            vault[..29].to_vec(),
            vec![0; 32],
            "a vault_balance key is not a node id",
        ),
        (
            Table::VaultBalance,
            vault.clone(),
            vec![1, 2],
            "a malformed vault_balance value",
        ),
        (
            Table::NfLocation,
            id.clone(),
            vec![1, 2],
            "a malformed nf_location value",
        ),
        (
            Table::NfLocation,
            resource[..29].to_vec(),
            nf_location_value(2, Some(&vault[..])),
            "an nf_location key shorter than a node id",
        ),
        (Table::NfMint, id, vec![1, 2], "a malformed nf_mint value"),
        (
            Table::KvKey,
            [vault.clone(), vec![7; 10]].concat(),
            vec![1, 2],
            "a malformed KvKey value",
        ),
    ];
    for (table, key, value, refusal) in cases {
        let found = seed_result(None, &[(table, key, value)]);
        assert!(found.contains(refusal), "{table:?}: {found}");
    }
}
