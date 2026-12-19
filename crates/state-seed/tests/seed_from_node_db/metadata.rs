use super::*;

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
    let (store, report) = seed_both_ways(dir.path(), radixd_state_seed::DEFAULT_REWRITE_SCAN);
    let view =
        NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec-view")).unwrap();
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
            .and_then(|v| radixd_index_store::decode_nf_mint(&v))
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
