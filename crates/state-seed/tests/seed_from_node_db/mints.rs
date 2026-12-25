use super::*;
use radixd_index_store::Rows;

/// The badge's #9 location after a seed whose tombstone leaf is at version 2.
fn seeded_burn(history: &History) -> (Option<Vec<u8>>, radixd_state_seed::SeedReport) {
    seeded_burn_scanning(history, radixd_state_seed::DEFAULT_REWRITE_SCAN)
}

/// [`seeded_burn`], reading at most `scan` receipts back.
fn seeded_burn_scanning(
    history: &History,
    scan: u64,
) -> (Option<Vec<u8>>, radixd_state_seed::SeedReport) {
    let dir = tempfile::tempdir().unwrap();
    let (_primary, _) = write_node_full(&dir.path().join("node"), Some(3), false, &[], history);
    let (store, report) = seed_both_ways(dir.path(), scan);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let key = [badge.as_bytes(), &id_key(9)[..]].concat();
    (store.lookup(Table::NfLocation, &key).unwrap(), report)
}

#[test]
fn a_burn_is_located_at_its_receipt_or_read_back_to_it() {
    let history = |burned_at: Vec<u64>, pruned_below| History {
        account_changes: None,
        pruned_below,
        burned_at,
        ..History::default()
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
    // With no reading back allowed, the leaf's version stays.
    let (location, report) = seeded_burn_scanning(&history(vec![1], 0), 0);
    assert_eq!(location, Some(nf_location_value(2, None)));
    assert_eq!(
        (
            report.location_versions_unverifiable,
            report.location_scan_versions
        ),
        (1, 0)
    );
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
    let (store, report) = seed_both_ways(dir.path(), radixd_state_seed::DEFAULT_REWRITE_SCAN);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let order: Vec<(u64, u32, u64, u64)> = store
        .scan_prefix(Table::NfMintOrder, badge.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(key, count)| {
            let (_, version, place, id) =
                radixd_index_store::decode_first_seen_order_key(&key).unwrap();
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
        let (minted, known) = radixd_index_store::decode_first_seen(&row).unwrap();
        let unknown = radixd_index_store::PLACE_UNKNOWN;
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
    let unknown = radixd_index_store::PLACE_UNKNOWN;
    let history = |minted_at, burned_at, pruned_below| History {
        pruned_below,
        burned_at,
        minted_at,
        metadata_created_at: Vec::new(),
        metadata_updated_at: Vec::new(),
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
    // Reading back to #1's mint at 1 passes another id that receipt minted (#3, not in the
    // index): only #1 is dated there.
    let (order, report) = seeded_mints(&history(vec![(1, vec![3, 1])], vec![], 0));
    assert_eq!(order, [(1, 1, 1, 1)]);
    assert_eq!(
        (
            report.mint_versions_corrected,
            report.data_versions_corrected
        ),
        (1, 1)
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

#[test]
fn a_receipt_that_does_not_decode_while_reading_a_mint_back_stops_the_seed_naming_it() {
    // #1's leaf (2) only rewrote it: its mint at 1 is read back, and receipt 1 is not a receipt.
    let dir = tempfile::tempdir().unwrap();
    let history = History {
        minted_at: vec![(1, vec![1])],
        ..History::default()
    };
    let (primary, _w) = write_node_full(&dir.path().join("node"), Some(3), false, &[], &history);
    let receipts = primary.cf_handle(RECEIPTS).unwrap();
    primary
        .put_cf(receipts, 1u64.to_be_bytes(), [0xff, 1, 2])
        .unwrap();
    drop(primary);
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let found = format!(
        "{:?}",
        radixd_state_seed::seed_with(&view, &store, 100, 100).map(|_| ())
    );
    assert!(found.starts_with("Err(Rule(Receipt(\"1: "), "{found}");
}
