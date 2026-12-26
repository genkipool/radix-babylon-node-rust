//! What a validator did between two epochs, against the Gateway's own query over a plain list of
//! its epochs. Simulated epochs; the real ones are compared with the mainnet Gateway by hand.

use std::collections::BTreeMap;

use radix_common::types::EntityType;
use radixd_index_store::Store;
use radixd_ledger_types::test_support::test_node_be as node;
use radixd_testdata::fuzz::Rng;

use super::*;

/// The Gateway's cumulative rows: each active epoch with the totals up to it.
type Cumulative = BTreeMap<u64, Uptime>;

/// `ValidatorsUptimeStatistics`' query: `h`, the last row up to `to`, less `l`, the first from
/// `from` on and before `h`.
fn as_the_gateway(rows: &Cumulative, from: u64, to: u64) -> Uptime {
    let Some((h_epoch, h)) = rows.range(..=to).next_back() else {
        return Uptime::default();
    };
    match rows.iter().find(|(epoch, _)| **epoch >= from) {
        Some((l_epoch, l)) if l_epoch < h_epoch => Uptime {
            made: h.made - l.made,
            missed: h.missed - l.missed,
            epochs: h.epochs - l.epochs,
        },
        _ => *h,
    }
}

/// The table's rows and the Gateway's of a validator active in `epochs`.
fn rows_of(validator: &NodeId, epochs: &[(u64, u64, u64)]) -> (Vec<TableRow>, Cumulative) {
    let mut sum = Uptime::default();
    let mut rows: BTreeMap<u64, UptimeRow> = BTreeMap::new();
    let mut cumulative = Cumulative::new();
    for &(epoch, made, missed) in epochs {
        rows.entry(uptime_row_of(epoch))
            .or_insert_with(|| UptimeRow::going_on_from(sum))
            .set(epoch, made, missed);
        sum = Uptime {
            made: sum.made + made,
            missed: sum.missed + missed,
            epochs: sum.epochs + 1,
        };
        cumulative.insert(epoch, sum);
    }
    let rows = rows
        .into_iter()
        .map(|(at, row)| {
            let key = uptime_key(&validator.0, at);
            (Table::ValidatorEpoch, key, row.to_bytes())
        })
        .collect();
    (rows, cumulative)
}

type TableRow = (Table, Vec<u8>, Vec<u8>);

#[test]
fn the_part_between_two_epochs_is_the_gateways() {
    let mut rng = Rng(0x7f_4a_7c_15);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    // Active always, half the time, seldom (rows with none between) and never.
    let mut wanted = Vec::new();
    for (n, one_in) in [(1, 1), (2, 2), (3, 300), (4, 0)] {
        let validator = node(EntityType::GlobalValidator, n);
        let epochs: Vec<_> = (500..2500)
            .filter(|_| one_in > 0 && rng.next_u64().is_multiple_of(one_in))
            .collect();
        let epochs: Vec<_> = epochs
            .into_iter()
            .map(|epoch| (epoch, rng.next_u64() % 300, rng.next_u64() % 3))
            .collect();
        let (rows, cumulative) = rows_of(&validator, &epochs);
        store.seed(&rows).unwrap();
        wanted.push((validator, cumulative));
    }
    let view = store.view();
    for _ in 0..4000 {
        let (validator, cumulative) = &wanted[rng.below(wanted.len())];
        let mut epoch = || 400 + rng.next_u64() % 2300;
        let (from, to) = (epoch(), epoch());
        for from in [from, 0, to, to.saturating_sub(1)] {
            assert_eq!(
                uptime_between(&view, validator, (from, to), 0).unwrap(),
                Some(as_the_gateway(cumulative, from, to)),
                "{validator:?} {from} {to}"
            );
        }
    }
}

#[test]
fn an_index_with_part_of_the_epochs_gives_only_what_they_tell() {
    let validator = node(EntityType::GlobalValidator, 1);
    let (rows, _) = rows_of(&validator, &[(1000, 5, 0), (1001, 6, 1), (1010, 7, 0)]);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.seed(&rows).unwrap();
    let view = store.view();
    let between = |from, to| uptime_between(&view, &validator, (from, to), 1000).unwrap();
    let did = |made, missed, epochs| {
        Some(Uptime {
            made,
            missed,
            epochs,
        })
    };
    assert_eq!(between(1000, 1001), did(6, 1, 1));
    assert_eq!(between(1000, 5000), did(13, 1, 2));
    assert_eq!(between(1001, 1010), did(7, 0, 1));
    // From before them, up to before them, and what takes the totals from genesis.
    for (from, to) in [
        (999, 1010),
        (0, 1010),
        (1000, 1000),
        (1002, 1010),
        (1011, 1012),
        (1000, 900),
    ] {
        assert_eq!(between(from, to), None, "{from} {to}");
    }
}

#[test]
fn rows_that_do_not_read_are_an_error() {
    let validator = node(EntityType::GlobalValidator, 1);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let torn = (
        Table::ValidatorEpoch,
        uptime_key(&validator.0, 4),
        vec![0x80],
    );
    let mark = (Table::Checkpoint, UPTIME_FROM.to_vec(), vec![1, 2]);
    store.seed(&[torn, mark]).unwrap();
    let view = store.view();
    assert!(uptime_from(&view).is_err());
    assert!(uptime_between(&view, &validator, (0, 2000), 0).is_err());
    // Read for the first epoch only.
    assert!(uptime_between(&view, &validator, (0, 1000), 0).is_err());
}
