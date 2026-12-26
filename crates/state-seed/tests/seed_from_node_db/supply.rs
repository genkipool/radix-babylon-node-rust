//! Supply totals from every receipt: mainnet's genesis receipts give the rows the follower
//! writes from the same transactions (whose totals match the mainnet Gateway's), and so does the
//! state of a node missing a receipt; receipts that do not add up give none.
use super::*;
use radixd_index_store::Rows;
use radixd_state_seed::{TotalsSeed, seed_totals};

/// Mainnet's genesis (versions 1 to 9) from the corpus every `cargo test` has.
fn genesis() -> Vec<radixd_ledger_source::Transaction> {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30)
        .unwrap()
        .transactions
}

/// A node holding `receipts` (version, bytes) and nothing else a supply pass reads.
pub(crate) fn node_with(dir: &Path, receipts: &[(u64, Vec<u8>)]) -> NodeDb {
    let mut options = Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    let families = [
        SUBSTATES,
        ANCESTRY,
        IDENTIFIERS,
        RECEIPTS,
        TREE,
        RAW_TRANSACTIONS,
        SUBINTENTS,
    ];
    let db = DB::open_cf(&options, dir.join("node"), families).unwrap();
    for (version, bytes) in receipts {
        db.put_cf(
            db.cf_handle(RECEIPTS).unwrap(),
            version.to_be_bytes(),
            bytes,
        )
        .unwrap();
    }
    db.flush_cf(db.cf_handle(RECEIPTS).unwrap()).unwrap();
    drop(db);
    NodeDb::open_secondary(&dir.join("node"), &dir.join("sec")).unwrap()
}

fn rows(store: &Store) -> Vec<(Vec<u8>, Vec<u8>)> {
    store
        .rows_from(Table::ResourceSupply, &[], usize::MAX)
        .unwrap()
}

fn marked(store: &Store) -> bool {
    store
        .lookup(Table::Checkpoint, radixd_index_store::SUPPLY_KNOWN)
        .unwrap()
        .is_some()
}

#[test]
fn genesis_totals_seeded_from_receipts_is_what_the_follower_writes() {
    let txs = genesis();
    let tip = txs.last().unwrap().state_version;
    // The follower, from the first transaction: a row at every change.
    let followed_dir = tempfile::tempdir().unwrap();
    let followed = Arc::new(Store::open(followed_dir.path(), false).unwrap());
    Pipeline::resume(followed.clone(), 16)
        .unwrap()
        .take_page(&txs)
        .unwrap();
    // Each resource's last row.
    let mut last: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for (key, value) in rows(&followed) {
        match last.last_mut() {
            Some(prev) if prev.0[..30] == key[..30] => *prev = (key, value),
            _ => last.push((key, value)),
        }
    }
    assert!(last.len() > 1, "genesis mints more than one resource");

    let dir = tempfile::tempdir().unwrap();
    let receipts: Vec<(u64, Vec<u8>)> = txs
        .iter()
        .map(|t| (t.state_version, t.receipt.clone()))
        .collect();
    let node = node_with(dir.path(), &receipts);
    for threads in [1, 3] {
        let store = Store::open(&dir.path().join(format!("index-{threads}")), false).unwrap();
        let done = seed_totals(&node, &store, tip, threads).unwrap();
        assert_eq!(
            done,
            TotalsSeed {
                receipts_read: tip,
                resources: last.len() as u64,
                from_genesis: true,
                uptime_rows: 0,
                // Compared with the follower's in `badges`; without raw transactions, no more.
                role_badges: done.role_badges,
                implicit_badges: 0,
                // Nothing told what the vaults hold: every id is one that left.
                vault_ids: 0,
                left_vault_ids: done.left_vault_ids,
            }
        );
        assert_eq!(rows(&store), last, "{threads} threads");
        assert!(marked(&store));

        // Seeded again, as a seed cut short is redone: the same rows, nothing left over.
        store
            .seed(&[(Table::ResourceSupply, vec![0xee; 38], vec![0; 64])])
            .unwrap();
        seed_totals(&node, &store, tip, threads).unwrap();
        assert_eq!(rows(&store), last);
    }
}

#[test]
fn a_missing_receipt_leaves_the_totals_to_the_state_and_clears_a_cut_short_seed() {
    let txs = genesis();
    let tip = txs.last().unwrap().state_version;
    // Version 1 is gone, as on a pruned node.
    let receipts: Vec<(u64, Vec<u8>)> = txs
        .iter()
        .skip(1)
        .map(|t| (t.state_version, t.receipt.clone()))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &receipts);
    let store = Store::open(&dir.path().join("index"), false).unwrap();
    // The rows the seed has written by then, as the follower does.
    let followed_dir = tempfile::tempdir().unwrap();
    let followed = Arc::new(Store::open(followed_dir.path(), false).unwrap());
    Pipeline::resume(followed.clone(), 16)
        .unwrap()
        .take_page(&txs)
        .unwrap();
    for table in [
        Table::VaultBalance,
        Table::VaultResource,
        Table::GlobalEntity,
        Table::NfMintOrder,
    ] {
        let kept = followed.scan_prefix(table, &[]).unwrap().into_iter();
        let kept: Vec<_> = kept.map(|(k, v)| (table, k, v)).collect();
        store.seed(&kept).unwrap();
    }
    // Each resource's last totals, at the tip.
    let mut last = std::collections::BTreeMap::new();
    for (key, value) in rows(&followed) {
        last.insert([&key[..30], &tip.to_be_bytes()[..]].concat(), value);
    }
    // What an earlier seed from a node that still kept every receipt left.
    store
        .seed(&[
            (Table::ResourceSupply, vec![0xee; 38], vec![0; 64]),
            (
                Table::Checkpoint,
                radixd_index_store::SUPPLY_KNOWN.to_vec(),
                Vec::new(),
            ),
        ])
        .unwrap();
    let done = seed_totals(&node, &store, tip, 2).unwrap();
    assert_eq!(
        done,
        TotalsSeed {
            receipts_read: tip - 1,
            resources: last.len() as u64,
            from_genesis: false,
            uptime_rows: 0,
            role_badges: 0,
            implicit_badges: 0,
            vault_ids: 0,
            left_vault_ids: done.left_vault_ids,
        }
    );
    assert_eq!(rows(&store), last.into_iter().collect::<Vec<_>>());
    assert!(marked(&store));
}

/// Receipts by version, as a node keeps them.
type Receipts = Vec<(u64, Vec<u8>)>;

/// A receipt whose only event is `name` from `resource`'s main module, with `data`.
pub(crate) fn receipt_with_event(resource: NodeId, name: &str, data: Vec<u8>) -> Vec<u8> {
    let receipt = LedgerTransactionReceiptV1 {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: vec![ApplicationEvent {
            type_id: EventTypeIdentifier(Emitter::Method(resource, ModuleId::Main), name.into()),
            data,
        }],
    };
    scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap()
}

#[test]
fn receipts_that_do_not_add_up_stop_the_seed() {
    let resource = node(EntityType::GlobalFungibleResourceManager, 5);
    #[derive(ScryptoSbor)]
    struct Amount {
        amount: Decimal,
    }
    let burn = |amount: &str| {
        let amount = Decimal::try_from(amount).unwrap();
        receipt_with_event(
            resource,
            "BurnFungibleResourceEvent",
            scrypto_encode(&Amount { amount }).unwrap(),
        )
    };
    let mint = |amount: &str| {
        let amount = Decimal::try_from(amount).unwrap();
        receipt_with_event(
            resource,
            "MintFungibleResourceEvent",
            scrypto_encode(&Amount { amount }).unwrap(),
        )
    };
    let cases: Vec<(Receipts, String)> = vec![
        // More burned than ever minted: the error names the last change.
        (
            vec![(1, mint("1")), (2, burn("2"))],
            format!("Rule(Supply(2, BurnedMoreThanMinted({resource:?})))"),
        ),
        // A mint event whose data is not an amount.
        (
            vec![
                (1, mint("1")),
                (
                    2,
                    receipt_with_event(resource, "MintFungibleResourceEvent", vec![0x5c]),
                ),
            ],
            format!("Rule(Supply(2, Undecodable({resource:?})))"),
        ),
        // A receipt that is not one.
        (
            vec![(1, mint("1")), (2, vec![0x5c, 0x00])],
            "Rule(Receipt(\"2: ".to_owned(),
        ),
    ];
    for (receipts, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        let node = node_with(dir.path(), &receipts);
        let store = Store::open(&dir.path().join("index"), false).unwrap();
        let refused = format!("{:?}", seed_totals(&node, &store, 2, 1).unwrap_err());
        assert!(refused.starts_with(&expected), "{refused}");
        assert!(!marked(&store));
    }
    // The same mint and a smaller burn add up: minted 1, burned 0.5 at version 2.
    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &[(1, mint("1")), (2, burn("0.5"))]);
    let store = Store::open(&dir.path().join("index"), false).unwrap();
    seed_totals(&node, &store, 2, 1).unwrap();
    let half = radix_common::math::U256::from(500_000_000_000_000_000u64);
    let supply = radixd_ingest::Supply {
        minted: half * radix_common::math::U256::from(2u8),
        burned: half,
    }
    .to_bytes()
    .to_vec();
    assert_eq!(
        rows(&store),
        [(
            [resource.as_bytes(), &2u64.to_be_bytes()[..]].concat(),
            supply
        )]
    );
}
