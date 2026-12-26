//! `last_versioned` against a plain search of every row, on many random tables.

use super::versions_end;
use crate::{Batch, Marker, Rows, Store, Table, marker_key};
use radixd_testdata::fuzz::Rng;

/// Prefixes of one length (as a table's nodes are), the all-0xff one included.
const PREFIXES: [[u8; 2]; 4] = [[0, 0], [7, 0xff], [8, 0], [0xff, 0xff]];
/// Versions at both ends and around them.
const VERSIONS: [u64; 7] = [0, 1, 2, 5, 6, u64::MAX - 1, u64::MAX];

/// What `last_versioned` must give, from every row.
fn expected(rows: &[(Vec<u8>, Vec<u8>)], prefix: &[u8], at: u64) -> Option<(u64, Vec<u8>)> {
    rows.iter()
        .filter(|(k, _)| k.starts_with(prefix))
        .map(|(k, v)| (k, u64::from_be_bytes(k[2..10].try_into().unwrap()), v))
        .filter(|(_, version, _)| *version <= at)
        .max_by(|a, b| a.0.cmp(b.0))
        .map(|(_, version, v)| (version, v.clone()))
}

#[test]
fn last_versioned_is_the_last_row_of_the_prefix_at_or_before_the_version() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for round in 0..200u32 {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let mut rows = std::collections::BTreeMap::new();
        for n in 0..rng.next_u64() % 12 {
            let tail = &[0u8, 1, 0xff][..usize::try_from(rng.next_u64() % 4).unwrap()];
            let key = [
                &rng.pick(&PREFIXES)[..],
                &rng.pick(&VERSIONS).to_be_bytes(),
                tail,
            ]
            .concat();
            rows.insert(key, n.to_be_bytes().to_vec());
        }
        let mut batch = Batch::new(1, 1);
        for (k, v) in &rows {
            batch.put(Table::NfMintOrder, k.clone(), v.clone());
        }
        // Another table's rows are never read.
        batch.put(
            Table::LockerTouch,
            [&[0xff; 2][..], &[0; 8]].concat(),
            vec![9],
        );
        store.commit(&batch).unwrap();
        let rows: Vec<_> = rows.into_iter().collect();
        let mut seeker = store.seeker(Table::NfMintOrder);
        for prefix in PREFIXES {
            for at in VERSIONS {
                let want = expected(&rows, &prefix, at);
                let got = store.last_versioned(Table::NfMintOrder, &prefix, at);
                assert_eq!(got.unwrap(), want, "round {round}, {prefix:?} at {at}");
                // One seeker answers lookups in any order, as a fresh one would.
                let again = seeker.last_versioned(&prefix, at).unwrap();
                assert_eq!(again, want, "round {round}, {prefix:?} at {at}, seeker");
            }
        }
    }
}

#[test]
fn a_row_at_the_end_is_past_it_and_a_row_too_short_for_a_version_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut batch = Batch::new(1, 1);
    batch.put(Table::KvCount, vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 3], vec![3]);
    // The prefix and seven bytes: it sorts just below version 3's row.
    batch.put(Table::KvCount, vec![1, 0, 0, 0, 0, 0, 0, 0, 0], vec![7]);
    store.commit(&batch).unwrap();
    assert_eq!(
        store.last_versioned(Table::KvCount, &[1, 0], 9).unwrap(),
        Some((3, vec![3]))
    );
    // At 2 the row at version 3 is the end itself, so the row read is the short one.
    assert_eq!(
        store.last_versioned(Table::KvCount, &[1, 0], 2).unwrap(),
        None
    );
    // Under another prefix nothing is found at all.
    assert_eq!(store.last_versioned(Table::KvCount, &[0], 9).unwrap(), None);
}

/// `marked` against a plain search of every row, on many random tables.
#[test]
fn marked_is_the_markers_nearest_version_on_the_side_asked_for() {
    // Neighbours in the table, whose rows a seek past an end falls on.
    let markers = [
        Marker::User,
        Marker::EpochChange,
        Marker::Affected([0xff; 30]),
        Marker::Emitter([0; 30]),
    ];
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for round in 0..200u32 {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let rows: Vec<(Marker, u64)> = (0..rng.next_u64() % 12)
            .map(|_| (rng.pick(&markers), rng.pick(&VERSIONS)))
            .collect();
        let mut batch = Batch::new(1, 1);
        for (marker, version) in &rows {
            batch.put(Table::TxMarker, marker_key(*marker, *version), Vec::new());
        }
        store.commit(&batch).unwrap();
        let mut seeker = store.seeker(Table::TxMarker);
        for marker in markers {
            let of = || rows.iter().filter(|(m, _)| *m == marker).map(|(_, v)| *v);
            for from in VERSIONS {
                let after = seeker.marked(marker, from, true).unwrap();
                assert_eq!(after, of().filter(|v| *v >= from).min(), "round {round}");
                let before = seeker.marked(marker, from, false).unwrap();
                assert_eq!(before, of().filter(|v| *v <= from).max(), "round {round}");
            }
        }
    }
}

#[test]
fn the_end_of_every_version_is_the_next_prefix() {
    assert_eq!(
        versions_end(&[1, 2], 4),
        Some(vec![1, 2, 0, 0, 0, 0, 0, 0, 0, 5])
    );
    assert_eq!(versions_end(&[1, 0xff], u64::MAX), Some(vec![2]));
    assert_eq!(
        versions_end(&[0xfe, 0xff, 0xff], u64::MAX),
        Some(vec![0xff])
    );
    assert_eq!(versions_end(&[0xff, 0xff], u64::MAX), None);
    assert_eq!(versions_end(&[], u64::MAX), None);
}
