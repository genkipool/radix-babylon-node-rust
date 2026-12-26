//! `validator_epoch` rows against a plain list of what each validator did. Simulated events:
//! the seed's test reads mainnet's own epoch changes.
use std::collections::BTreeMap;

use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::{Emitter, EventTypeIdentifier};
use radixd_index_store::{Uptime, decode_uptime_key};
use radixd_ledger_types::ApplicationEvent;
use radixd_testdata::fuzz::Rng;

use super::*;

/// An epoch change that concludes `epoch`: each validator with its proposals made and missed.
fn change(epoch: u64, did: &[(NodeId, u64, u64)]) -> LedgerTransactionReceipt {
    let mut receipt = empty_receipt();
    receipt.application_events = did
        .iter()
        .map(|(validator, made, missed)| {
            let none = Decimal::ZERO;
            let data = (Epoch::of(epoch), none, none, none, none, *made, *missed);
            ApplicationEvent {
                type_id: EventTypeIdentifier(
                    Emitter::Method(*validator, ModuleId::Main),
                    "ValidatorEmissionAppliedEvent".into(),
                ),
                data: scrypto_encode(&data).unwrap_or_default(),
            }
        })
        .collect();
    receipt
}

fn mark(store: &Store) -> Option<u64> {
    #![allow(clippy::unwrap_used, reason = "test")]
    store
        .lookup(Table::Checkpoint, UPTIME_FROM)
        .unwrap()
        .map(|value| decode_u64_value(&value).unwrap())
}

/// The totals up to and with `epoch`, read as a request would: from the last row at or before.
fn up_to(store: &Store, validator: &NodeId, epoch: u64) -> Uptime {
    #![allow(clippy::unwrap_used, reason = "test")]
    let last = store
        .last_versioned(
            Table::ValidatorEpoch,
            validator.as_bytes(),
            uptime_row_of(epoch),
        )
        .unwrap();
    last.map_or_else(Uptime::default, |(at, value)| {
        let row = UptimeRow::from_bytes(&value).unwrap();
        row.up_to(at, epoch).unwrap()
    })
}

#[test]
fn totals_run_across_rows_and_stretches_as_a_plain_sum() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let mut rng = Rng(0x51_7c_c1_b7);
    // From genesis, and an index that starts later.
    for (first, from) in [(1u64, 0u64), (50, 1000)] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let validators = [1, 2, 3].map(|n| node(EntityType::GlobalValidator, n));
        let mut did: BTreeMap<(NodeId, u64), (u64, u64)> = BTreeMap::new();
        let (mut version, mut epoch) = (first, 1000);
        while epoch < 2100 {
            // Some stretches hold several epoch changes, some none.
            let mut receipts = vec![(version, empty_receipt())];
            for _ in 0..rng.below(60) {
                version += 1;
                // The first validator is active in every epoch, the last in few.
                let active: Vec<_> = (0u64..)
                    .zip(validators)
                    .filter_map(|(n, v)| {
                        let active = n == 0 || rng.next_u64().is_multiple_of(n * n * 40);
                        active.then(|| (v, rng.next_u64() % 300, rng.next_u64() % 3))
                    })
                    .collect();
                did.extend(
                    active
                        .iter()
                        .map(|(v, made, missed)| ((*v, epoch), (*made, *missed))),
                );
                receipts.push((version, change(epoch, &active)));
                epoch += 1;
            }
            version += 1;
            let batch = stretch_batch(&receipts, &mut Ancestry::default(), &store).unwrap();
            store.commit(&batch).unwrap();
        }
        assert_eq!(mark(&store), Some(from));
        for validator in &validators {
            let mut sum = Uptime::default();
            for epoch in 990..2200 {
                if let Some((made, missed)) = did.get(&(*validator, epoch)) {
                    sum.made += made;
                    sum.missed += missed;
                    sum.epochs += 1;
                }
                assert_eq!(
                    up_to(&store, validator, epoch),
                    sum,
                    "{validator:?} {epoch}"
                );
            }
            assert!(sum.epochs > 0);
        }
        let rows = store.scan_prefix(Table::ValidatorEpoch, b"").unwrap();
        assert!(rows.iter().all(|(key, _)| decode_uptime_key(key).is_some()));
    }
}

#[test]
fn an_index_not_from_genesis_has_no_mark_until_an_epoch_change() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let validator = node(EntityType::GlobalValidator, 1);
    let commit = |version, receipt| {
        let batch = stretch_batch(&[(version, receipt)], &mut Ancestry::default(), &store).unwrap();
        store.commit(&batch).unwrap();
    };
    commit(9, empty_receipt());
    assert_eq!(mark(&store), None);
    commit(10, change(300, &[(validator, 1, 0)]));
    assert_eq!(mark(&store), Some(300));
    commit(11, change(301, &[(validator, 1, 0)]));
    assert_eq!(mark(&store), Some(300));
}

#[test]
fn an_emission_or_a_row_that_does_not_read_stops_the_stretch() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let [torn, full] = [1, 2].map(|n| node(EntityType::GlobalValidator, n));
    let mut rows = Batch::new(1, 1);
    // Ends in the middle of a number.
    rows.put(Table::ValidatorEpoch, uptime_key(&torn.0, 0), vec![0x80]);
    let mut most = UptimeRow::default();
    most.set(3, u64::MAX, 0);
    most.set(4, 1, 0);
    rows.put(
        Table::ValidatorEpoch,
        uptime_key(&full.0, 0),
        most.to_bytes(),
    );
    store.commit(&rows).unwrap();
    let index =
        |receipt| stretch_batch(&[(2, receipt)], &mut Ancestry::default(), &store).unwrap_err();
    assert_eq!(
        index(change(5, &[(torn, 1, 0)])),
        IndexError::Store(2, "malformed ValidatorEpoch row".into())
    );
    assert_eq!(
        index(change(256, &[(full, 1, 0)])),
        IndexError::Uptime(2, full)
    );
    let mut undecodable = change(5, &[(torn, 1, 0)]);
    undecodable.application_events[0].data = vec![1, 2];
    assert_eq!(index(undecodable), IndexError::Uptime(2, torn));
}
