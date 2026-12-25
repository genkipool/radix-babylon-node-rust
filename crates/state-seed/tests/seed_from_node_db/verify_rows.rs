//! Rows a seed cut short left in the index, checked against the receipts: what no change index
//! or receipt can date stays as it is and is counted, and a receipt that cannot be read stops
//! the seed.
use super::*;
use radixd_index_store::Rows;

/// The seed of the usual node (its vault changed at 2, the account's changes indexed, the ids
/// minted at 2), with
/// `leftover` rows already in the index and the node's database changed by `edit`.
fn seed_left(
    leftover: &[(Table, Vec<u8>, Vec<u8>)],
    edit: impl FnOnce(&DB),
) -> (
    tempfile::TempDir,
    Store,
    Result<radixd_state_seed::SeedReport, String>,
) {
    let history = History {
        vault_changed_at: vec![2],
        account_changes: Some(vec![1, 2, 3]),
        // Mints confirmed at the leaf: their read back does not reach 1.
        minted_at: vec![(2, NF_IDS.to_vec())],
        ..History::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let (primary, _) = write_node_full(&dir.path().join("node"), Some(3), false, &[], &history);
    edit(&primary);
    drop(primary);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    store.seed(leftover).unwrap();
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, 100).map_err(|e| format!("{e:?}"));
    (dir, store, report)
}

/// The badge's id #7, which no vault holds: its location row, left at `version` in the main
/// non-fungible vault.
fn id_seven_left_at(version: u64) -> (Table, Vec<u8>, Vec<u8>) {
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let nf_vault = node(EntityType::InternalNonFungibleVault, 8);
    (
        Table::NfLocation,
        [badge.as_bytes(), &id_key(7)[..]].concat(),
        nf_location_value(version, Some(nf_vault.as_bytes())),
    )
}

/// The receipt at version 3 also making `change` to the key `key` of the main non-fungible
/// vault's ids.
fn nf_vault_id(key: SubstateKey, change: SubstateChangeAction) -> impl FnOnce(&DB) {
    move |db| {
        let receipts = db.cf_handle(RECEIPTS).unwrap();
        let bytes = db.get_cf(receipts, 3u64.to_be_bytes()).unwrap().unwrap();
        let mut receipt = radixd_ledger_types::decode_receipt(&bytes).unwrap();
        receipt
            .state_changes
            .substate_level_changes
            .by_node_id
            .entry(node(EntityType::InternalNonFungibleVault, 8))
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(65))
            .or_insert_with(index_map_new)
            .insert(key, change);
        let bytes = scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap();
        db.put_cf(receipts, 3u64.to_be_bytes(), bytes).unwrap();
    }
}

/// The receipt at version 1 overwritten by bytes that are not a receipt.
fn unreadable_first(db: &DB) {
    db.put_cf(
        db.cf_handle(RECEIPTS).unwrap(),
        1u64.to_be_bytes(),
        [0xff, 1, 2],
    )
    .unwrap();
}

#[test]
fn a_balance_left_for_a_vault_without_parents_is_counted_unverifiable() {
    // No parent row ties the vault to an account: no change index can date it, so the receipts
    // below its version are read back (3, 2 and 1), and none changes it.
    let orphan = node(EntityType::InternalFungibleVault, 50);
    let left = vec![(
        Table::VaultBalance,
        orphan.as_bytes().to_vec(),
        vault_balance_value([7; 24], 4),
    )];
    let (_dir, _, before) = seed_left(&[], |_| ());
    let before = before.unwrap();
    let (_dir, store, report) = seed_left(&left, |_| ());
    let report = report.unwrap();
    assert_eq!(
        store.lookup(Table::VaultBalance, orphan.as_bytes()),
        Ok(Some(vault_balance_value([7; 24], 4)))
    );
    assert_eq!(
        (
            report.balance_versions_unverifiable,
            report.balance_versions_corrected,
            report.rewrite_scan_versions
        ),
        (
            before.balance_versions_unverifiable + 1,
            before.balance_versions_corrected,
            3
        )
    );
    // A receipt at 1 that does not decode: without the row, the supply totals (the last step)
    // stop the seed, after the vault's balance was dated 2; with it, the balance step's read
    // back stops it first, and the vault keeps its leaf version (4).
    let main_vault = node(EntityType::InternalFungibleVault, 7);
    let balance_version = |store: &Store| {
        let value = store.lookup(Table::VaultBalance, main_vault.as_bytes());
        decode_vault_balance(&value.unwrap().unwrap()).unwrap().1
    };
    for (left, version) in [(&[][..], 2), (&left[..], 4)] {
        let (_dir, store, report) = seed_left(left, unreadable_first);
        let found = report.unwrap_err();
        assert!(found.starts_with("Rule(Receipt(\"1: "), "{found}");
        assert_eq!(balance_version(&store), version);
    }
}

#[test]
fn an_id_withdrawn_below_its_location_does_not_date_it() {
    // #7 leaves the vault at 3 and nothing puts it there: its row stays at 4, unverifiable.
    // Reading back also passes 2, whose deposits (#1, #6) no row waits on.
    let delete = SubstateChangeAction::Delete { previous: unit() };
    let (_dir, store, report) = seed_left(
        &[id_seven_left_at(4)],
        nf_vault_id(SubstateKey::Map(id_key(7)), delete),
    );
    let report = report.unwrap();
    let (_, key, value) = id_seven_left_at(4);
    assert_eq!(store.lookup(Table::NfLocation, &key), Ok(Some(value)));
    assert_eq!(
        (
            report.location_versions_corrected,
            report.location_versions_unverifiable,
            report.location_scan_versions
        ),
        (0, 1, 3)
    );
}

#[test]
fn the_location_scan_ends_once_every_id_is_dated() {
    // #7 enters the vault at 3: found there, nothing below is read.
    let create = SubstateChangeAction::Create { new: unit() };
    let (_dir, store, report) = seed_left(
        &[id_seven_left_at(4)],
        nf_vault_id(SubstateKey::Map(id_key(7)), create),
    );
    let report = report.unwrap();
    let (_, key, value) = id_seven_left_at(3);
    assert_eq!(store.lookup(Table::NfLocation, &key), Ok(Some(value)));
    assert_eq!(
        (
            report.location_versions_corrected,
            report.location_scan_versions
        ),
        (1, 1)
    );
}

#[test]
fn an_id_key_a_receipt_cannot_read_stops_the_location_scan() {
    let create = SubstateChangeAction::Create { new: unit() };
    let (_dir, _, report) = seed_left(
        &[id_seven_left_at(4)],
        nf_vault_id(SubstateKey::Field(0), create),
    );
    let found = report.unwrap_err();
    assert!(
        found.starts_with("Rule(Receipt(\"3: UndecodableId"),
        "{found}"
    );
}
