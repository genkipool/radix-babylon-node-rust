//! The epochs each validator was active in, from the node's receipts: mainnet's own epoch
//! changes, and made-up ones over many rows against what the follower writes from the same.
use std::collections::BTreeMap;

use radixd_index_store::{UPTIME_FROM, UptimeRow, u64_value, uptime_key, uptime_row_of};
use radixd_indexer::stretch_batch;
use radixd_ingest::{Ancestry, validator_emissions};
use radixd_state_seed::seed_totals;
use radixd_testdata::fuzz::Rng;

use super::supply::node_with;
use super::*;

type Listed = Vec<(Vec<u8>, Vec<u8>)>;

fn rows(store: &Store) -> Listed {
    store.scan_prefix(Table::ValidatorEpoch, b"").unwrap()
}

fn mark(store: &Store) -> Option<Vec<u8>> {
    store.lookup(Table::Checkpoint, UPTIME_FROM).unwrap()
}

/// What a seed cut short left: a row of another validator and a mark.
fn leave_rows(store: &Store) {
    store
        .seed(&[
            (Table::ValidatorEpoch, vec![0xee; 38], vec![0; 3]),
            (Table::Checkpoint, UPTIME_FROM.to_vec(), u64_value(1)),
        ])
        .unwrap();
}

#[test]
fn mainnet_epoch_changes_give_each_active_validator_its_row() {
    let mut receipts = Vec::new();
    for path in radixd_testdata::mainnet_series("epoch").split(',') {
        let body = radixd_testdata::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        receipts.extend(
            page.transactions
                .into_iter()
                .map(|t| (t.state_version, t.receipt)),
        );
    }
    let tip = receipts.last().unwrap().0;
    let mut wanted: BTreeMap<Vec<u8>, UptimeRow> = BTreeMap::new();
    let mut first = None;
    for (_, receipt) in &receipts {
        let receipt = radixd_ledger_types::decode_receipt(receipt).unwrap();
        for e in validator_emissions(&receipt).unwrap() {
            first.get_or_insert(e.epoch);
            // The corpus' epochs are next to each other: one row holds them.
            let key = uptime_key(&e.validator.0, uptime_row_of(e.epoch));
            wanted
                .entry(key)
                .or_default()
                .set(e.epoch, e.made, e.missed);
        }
    }
    assert!(wanted.len() >= 90, "{}", wanted.len());
    let wanted: Listed = wanted
        .into_iter()
        .map(|(k, row)| (k, row.to_bytes()))
        .collect();

    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &receipts);
    let store = Store::open(&dir.path().join("index"), false).unwrap();
    leave_rows(&store);
    let done = seed_totals(&node, &store, tip, 2).unwrap();
    assert!(!done.from_genesis);
    assert_eq!(done.uptime_rows, wanted.len() as u64);
    assert_eq!(rows(&store), wanted);
    assert_eq!(mark(&store), first.map(u64_value));
}

/// The receipt of a change that concludes `epoch`, with each active validator's proposals.
fn change(epoch: u64, did: &[(NodeId, u64, u64)]) -> Vec<u8> {
    let events = did.iter().map(|(validator, made, missed)| {
        let none = Decimal::ZERO;
        let data = (Epoch::of(epoch), none, none, none, none, *made, *missed);
        ApplicationEvent {
            type_id: EventTypeIdentifier(
                Emitter::Method(*validator, ModuleId::Main),
                "ValidatorEmissionAppliedEvent".into(),
            ),
            data: scrypto_encode(&data).unwrap(),
        }
    });
    let mut receipt = radixd_ledger_types::test_support::empty_receipt();
    receipt.application_events = events.collect();
    scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap()
}

#[test]
fn seeded_rows_are_what_the_follower_writes() {
    let mut rng = Rng(0x2b_99_2d_df);
    let validators = [1, 2, 3].map(|n| node(EntityType::GlobalValidator, n));
    let all: Vec<(u64, Vec<u8>)> = (1..=1000)
        .map(|version| {
            // The first validator is active in every epoch, the others in some.
            let active: Vec<_> = (0u64..)
                .zip(validators)
                .filter_map(|(n, v)| {
                    let active = n == 0 || rng.next_u64().is_multiple_of(n * n * 40);
                    active.then(|| (v, rng.next_u64() % 300, rng.next_u64() % 3))
                })
                .collect();
            (version, change(5000 + version, &active))
        })
        .collect();
    // Every receipt, and a node that keeps them from version 301.
    for (skip, from) in [(0, 0), (300, 5301)] {
        let receipts = &all[skip..];
        let dir = tempfile::tempdir().unwrap();
        let followed = Store::open(&dir.path().join("followed"), false).unwrap();
        let decoded: Vec<_> = receipts
            .iter()
            .map(|(v, r)| (*v, radixd_ledger_types::decode_receipt(r).unwrap()))
            .collect();
        for stretch in decoded.chunks(70) {
            let batch = stretch_batch(stretch, &mut Ancestry::default(), &followed).unwrap();
            followed.commit(&batch).unwrap();
        }
        assert!(rows(&followed).len() > 8);

        let node = node_with(dir.path(), receipts);
        for threads in [1, 3] {
            let store = Store::open(&dir.path().join(format!("index-{threads}")), false).unwrap();
            leave_rows(&store);
            let done = seed_totals(&node, &store, 1000, threads).unwrap();
            assert_eq!(done.uptime_rows, rows(&followed).len() as u64);
            assert_eq!(
                rows(&store),
                rows(&followed),
                "from {from}, {threads} threads"
            );
            assert_eq!(mark(&store), Some(u64_value(from)));
            assert_eq!(mark(&store), mark(&followed));
        }
    }
}

#[test]
fn a_node_with_no_epoch_change_leaves_no_mark_and_a_bad_emission_stops_the_seed() {
    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &[(2, change(7, &[]))]);
    let store = Store::open(&dir.path().join("index"), false).unwrap();
    leave_rows(&store);
    seed_totals(&node, &store, 2, 1).unwrap();
    assert_eq!((rows(&store), mark(&store)), (Vec::new(), None));

    let validator = super::node(EntityType::GlobalValidator, 1);
    let bad =
        super::supply::receipt_with_event(validator, "ValidatorEmissionAppliedEvent", vec![0x5c]);
    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &[(1, bad)]);
    let store = Store::open(&dir.path().join("index"), false).unwrap();
    let refused = format!("{:?}", seed_totals(&node, &store, 1, 1).unwrap_err());
    assert_eq!(refused, format!("Rule(Uptime(1, {validator:?}))"));
    assert_eq!(mark(&store), None);
}
