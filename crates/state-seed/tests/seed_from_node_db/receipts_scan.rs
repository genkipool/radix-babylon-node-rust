//! Reading receipts back from the node: the first missing version, and threads that see what
//! one thread sees.
use super::*;

#[test]
fn reading_receipts_back_stops_at_the_first_missing_version() {
    let dir = tempfile::tempdir().unwrap();
    let (primary, _) = write_node(&dir.path().join("node"), Some(3));
    // Version 2's receipt is gone, as on a node that lost it: 1 is never reached.
    primary
        .delete_cf(primary.cf_handle(RECEIPTS).unwrap(), 2u64.to_be_bytes())
        .unwrap();
    primary
        .flush_cf(primary.cf_handle(RECEIPTS).unwrap())
        .unwrap();
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let mut seen = Vec::new();
    view.receipts()
        .back(5, |version, _| {
            seen.push(version);
            Ok(false)
        })
        .unwrap();
    assert_eq!(seen, [4, 3]);
    // Stopping when asked.
    let mut seen = Vec::new();
    view.receipts()
        .back(5, |version, _| {
            seen.push(version);
            Ok(true)
        })
        .unwrap();
    assert_eq!(seen, [4]);
}

/// Receipts `0..count` (each its version's bytes), with `missing` taken out.
fn node_with_receipts(dir: &Path, count: u64, missing: Option<u64>) -> NodeDb {
    let (primary, _) = write_node(&dir.join("node"), Some(3));
    let family = primary.cf_handle(RECEIPTS).unwrap();
    let mut batch = rocksdb::WriteBatch::default();
    for version in 0..count {
        if Some(version) != missing {
            batch.put_cf(family, version.to_be_bytes(), version.to_le_bytes());
        }
    }
    if let Some(version) = missing {
        batch.delete_cf(family, version.to_be_bytes());
    }
    primary.write(batch).unwrap();
    primary.flush_cf(family).unwrap();
    NodeDb::open_secondary(&dir.join("node"), &dir.join("sec")).unwrap()
}

/// What a scan hands on, how many receipts it says it read, and how it ended.
type ScanOutcome = (Vec<u64>, Result<u64, String>);

/// A scan's node, `below`, `count`, the version `sink` stops at and the one `map` fails at.
type ScanCase<'a> = (&'a NodeDb, u64, u64, Option<u64>, Option<u64>);

#[test]
fn reading_receipts_back_in_threads_sees_what_one_thread_sees() {
    // More than one window for every thread count below (131 072 versions per thread).
    const COUNT: u64 = 3 * 131_072 + 1_000;
    let dir = tempfile::tempdir().unwrap();
    let full = node_with_receipts(dir.path(), COUNT, None);
    let gap = tempfile::tempdir().unwrap();
    let gapped = node_with_receipts(gap.path(), COUNT, Some(200_123));
    // `map` keeps versions divisible by 7 and fails at `fail`; `sink` stops at `stop`.
    let map = |fail: Option<u64>| {
        move |version: u64, bytes: &[u8]| {
            assert_eq!(bytes, version.to_le_bytes());
            if Some(version) == fail {
                return Err(SeedFailure::NodeLayout(format!("bad {version}")));
            }
            Ok(version.is_multiple_of(7).then_some(version))
        }
    };
    let serial = |view: &NodeDb, below: u64, count: u64, stop: Option<u64>, fail: Option<u64>| {
        let (mut seen, mut read, map) = (Vec::new(), 0u64, map(fail));
        let end = view.receipts().back(below, |version, bytes| {
            read += 1;
            if let Some(v) = map(version, bytes)? {
                seen.push(v);
            }
            Ok(Some(version) == stop || read >= count)
        });
        (seen, end.map(|()| read).map_err(|e| format!("{e:?}")))
    };
    let parallel = |view: &NodeDb,
                    below: u64,
                    count: u64,
                    stop: Option<u64>,
                    fail: Option<u64>,
                    threads: usize|
     -> ScanOutcome {
        let mut seen = Vec::new();
        let end = view.receipts().back_parallel(
            below,
            count,
            threads,
            || map(fail),
            |version, v| {
                assert_eq!(version, v);
                seen.push(v);
                Ok(Some(version) == stop)
            },
        );
        (seen, end.map_err(|e| format!("{e:?}")))
    };
    let cases: [ScanCase<'_>; 8] = [
        (&full, COUNT, u64::MAX, None, None),
        (&full, COUNT, 200_000, None, None),
        (&full, 300_000, u64::MAX, None, None),
        // Stop where `sink` says, though `map` fails further down.
        (&full, COUNT, u64::MAX, Some(150_003), Some(100_000)),
        (&full, COUNT, u64::MAX, None, Some(270_001)),
        (&full, COUNT, u64::MAX, None, Some(0)),
        (&gapped, COUNT, u64::MAX, None, None),
        (&gapped, COUNT, u64::MAX, None, Some(100)),
    ];
    for (i, &(view, below, count, stop, fail)) in cases.iter().enumerate() {
        let (want, want_end) = serial(view, below, count, stop, fail);
        // A stop must hand on what precedes it: versions divisible by 7 are kept.
        for threads in [1, 2, 3, 5, 8] {
            let (got, got_end) = parallel(view, below, count, stop, fail, threads);
            assert_eq!(got_end, want_end, "case {i}, {threads} threads");
            assert!(
                got == want,
                "case {i}, {threads} threads: other versions handed on"
            );
        }
    }
    // The cases end as meant: all read, the cap, a stop, failures and the gap.
    assert_eq!(serial(&full, COUNT, u64::MAX, None, None).1, Ok(COUNT));
    assert_eq!(serial(&full, COUNT, 200_000, None, None).1, Ok(200_000));
    assert_eq!(
        serial(&full, COUNT, u64::MAX, Some(150_003), Some(100_000)).1,
        Ok(COUNT - 150_003)
    );
    assert!(
        serial(&full, COUNT, u64::MAX, None, Some(270_001))
            .1
            .is_err()
    );
    assert_eq!(
        serial(&gapped, COUNT, u64::MAX, None, None).1,
        Ok(COUNT - 200_124)
    );
}

#[test]
fn a_window_that_leaves_a_thread_without_work_repeats_no_version() {
    let dir = tempfile::tempdir().unwrap();
    let view = node_with_receipts(dir.path(), 20, None);
    // Five versions in slices of two: the fourth of four threads has none.
    let mut seen = Vec::new();
    let read = view.receipts().back_parallel(
        15,
        5,
        4,
        || |version, _: &[u8]| Ok(Some(version)),
        |version, _| {
            seen.push(version);
            Ok(false)
        },
    );
    assert_eq!(read.unwrap(), 5);
    assert_eq!(seen, [14, 13, 12, 11, 10]);
}

#[test]
fn raw_transactions_read_back_with_jumps_are_all_found() {
    let dir = tempfile::tempdir().unwrap();
    let (primary, _) = write_node(&dir.path().join("node"), Some(3));
    let family = primary.cf_handle(RAW_TRANSACTIONS).unwrap();
    for version in (10u64..20).filter(|&v| v != 13) {
        primary
            .put_cf(family, version.to_be_bytes(), version.to_le_bytes())
            .unwrap();
    }
    primary.flush_cf(family).unwrap();
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let mut raws = view.receipts().raw_back();
    // One after another, jumps down and up, the same one twice, and one the node lacks.
    for version in [19u64, 18, 15, 14, 13, 12, 17, 17, 10] {
        let raw = raws.at(version).unwrap();
        let want = (version != 13).then(|| version.to_le_bytes().to_vec());
        assert_eq!(raw.map(Vec::from), want, "version {version}");
    }
    assert!(format!("{raws:?}").contains("next: Some(9)"));
}
