use super::*;
use radixd_index_store::{HOLDERS_KNOWN, Rows, decode_holding, holding_key, u64_value};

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
    let ready = ready(&view, 100).unwrap();
    let report = seed(&view, &store, 100).unwrap();
    assert_eq!((ready, report.tip, report.epoch_start), (true, 5, 3));
    assert_eq!(report.epoch_start_roots, Some(roots(3)));
    assert_eq!((report.vault_balances, report.vault_resources), (3, 3));
    assert_eq!((report.parents, report.entity_vaults), (4, 3));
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
        (3, 0)
    );
    // Both ids entered at version 2, #1 before #6: newest first is #6, then #1.
    assert_eq!((report.nf_ids, report.totals.vault_ids), (2, 2));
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
    assert_seeded_inside_its_round(&store);
    // The tree's leaf says 4, but no receipt after the vault's creation at 2 changes its
    // balance: read back from 4, the last real change is 2.
    // The vault was created at version 2, second there.
    assert_eq!(
        store.lookup(Table::VaultBalance, w.vault.as_bytes()),
        Ok(Some(vault_balance_value(w.amount.attos().to_le_bytes(), 2)))
    );
    assert_eq!(report.balance_versions_corrected, 1);
    // The vault's history starts with that balance at that version.
    assert_eq!(
        store.scan_prefix(Table::VaultHistory, w.vault.as_bytes()),
        Ok(vec![(
            versioned_key(w.vault.as_bytes(), 2),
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

    assert_holders_seeded(&store, &w, &report);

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

/// The account holds what its three vaults do, since their last real change (not their leaves'),
/// one of them in a key-value store; and the index says it knows every holder.
fn assert_holders_seeded(store: &Store, w: &World, report: &radixd_state_seed::SeedReport) {
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    assert_eq!(report.holdings, 2);
    assert_eq!(
        store.scan_prefix(Table::Holding, &[]).unwrap().len(),
        2,
        "nobody else"
    );
    let coins = w.amount.checked_add(Decimal::ONE).unwrap();
    for (resource, amount) in [(w.xrd, coins), (badge, Decimal::from(2))] {
        let key = holding_key(w.account.as_bytes(), resource.as_bytes());
        let row = store.lookup(Table::Holding, &key).unwrap().unwrap();
        let held = decode_holding(&row).unwrap();
        assert_eq!(held.attos, amount.attos().to_le_bytes());
        assert_eq!(held.updated, 2);
        let count = store.lookup(Table::HolderOrder, resource.as_bytes());
        assert_eq!(count, Ok(Some(u64_value(1))));
    }
    let marked = store.lookup(Table::Checkpoint, HOLDERS_KNOWN);
    assert_eq!(marked, Ok(Some(Vec::new())));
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
        (5, 4, 3)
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
    let gone = node(EntityType::InternalFungibleVault, 13);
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
            balances: 4,
            owned: 3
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

#[test]
fn a_pruned_receipt_or_transaction_ends_the_search_back_before_any_cursor() {
    let refused = |epoch_end: u64, pruned_below: u64| {
        let dir = tempfile::tempdir().unwrap();
        let history = History {
            pruned_below,
            ..History::default()
        };
        let _node = write_node_full(
            &dir.path().join("node"),
            Some(epoch_end),
            false,
            &[],
            &history,
        );
        let view =
            NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
        let store = Store::open(&dir.path().join("index"), true).unwrap();
        let failure = seed(&view, &store, 100).unwrap_err();
        assert_eq!(store.cursor(), Ok(None));
        // Known beforehand, as what the node will have in time.
        assert!(!ready(&view, 100).unwrap());
        failure
    };
    // The epoch ends at 3, but its receipt is pruned: the search stops at 3, two read.
    assert!(matches!(
        refused(3, 4),
        SeedFailure::NoEpochStart {
            tip: 5,
            searched: 2
        }
    ));
    // The epoch ends at 5; the round updates at 3 and 4 are pruned: the search for the last
    // round stops at 4, one read.
    assert!(matches!(
        refused(5, 5),
        SeedFailure::NoRoundUpdate {
            tip: 5,
            searched: 1
        }
    ));
}

/// The round of the seed began at 4, but nothing before the seed's own version, 5, can be
/// answered.
fn assert_seeded_inside_its_round(store: &Store) {
    assert_eq!(radixd_indexer::rounds_known_from(store).unwrap(), Some(4));
    assert_eq!(radixd_indexer::seeded_at(store).unwrap(), 5);
}

/// A node's database that does not read is no node still to be waited for.
#[test]
fn a_node_whose_last_transaction_does_not_read_is_an_error_and_not_too_soon() {
    let dir = tempfile::tempdir().unwrap();
    let (primary, _) = write_node(&dir.path().join("node"), Some(3));
    let receipts = primary.cf_handle(RECEIPTS).unwrap();
    primary
        .put_cf(receipts, 5u64.to_be_bytes(), b"torn")
        .unwrap();
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    assert!(ready(&view, 100).is_err());
}
