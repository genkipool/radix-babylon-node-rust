use std::sync::atomic::{AtomicUsize, Ordering};

use rocksdb::{DB, Options};

use super::*;

/// A node whose receipts are the versions below `below` but `missing`.
fn node(dir: &std::path::Path, below: u64, missing: Option<u64>) -> NodeDb {
    let mut options = Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    let primary = DB::open_cf(&options, dir.join("node"), FAMILIES).unwrap();
    let family = primary.cf_handle(RECEIPTS).unwrap();
    for version in (1..below).filter(|v| Some(*v) != missing) {
        primary.put_cf(family, version.to_be_bytes(), []).unwrap();
    }
    primary.flush_cf(family).unwrap();
    drop(primary);
    NodeDb::open_secondary(&dir.join("node"), &dir.join("sec")).unwrap()
}

/// A result that is counted while it is held.
struct Held<'a>(&'a AtomicUsize);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Versions 40 to 79 each give a result, and one in ten of the others.
const fn gives(version: u64) -> bool {
    matches!(version, 40..80) || version.is_multiple_of(10)
}

/// What a scan did: versions handed on, what it returned, most held at once, ranges read.
type Scan = (Vec<u64>, Option<u64>, usize, usize);

/// Scans below 121 in ranges of 16 versions and 4 results at most; fails at `fails`, stops at `stops`.
fn scan(view: &NodeDb, threads: usize, fails: u64, stops: u64) -> Scan {
    let (now, peak, ranges) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    let mut seen = Vec::new();
    let read = view.receipts().back_in_slices(
        121,
        120,
        (threads, 16, 4),
        || {
            ranges.fetch_add(1, Ordering::SeqCst);
            |version, _: &[u8]| {
                if version == fails {
                    return Err(thread_panicked());
                }
                Ok(gives(version).then(|| {
                    peak.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    Held(&now)
                }))
            }
        },
        |version, _| {
            seen.push(version);
            Ok(version == stops)
        },
    );
    (seen, read.ok(), peak.into_inner(), ranges.into_inner())
}

#[test]
fn a_dense_stretch_is_handed_on_whole_and_never_held_whole() {
    let dir = tempfile::tempdir().unwrap();
    let view = node(dir.path(), 121, None);
    let want: Vec<u64> = (1..121).rev().filter(|&v| gives(v)).collect();
    for threads in 1..6 {
        let (seen, read, peak, ranges) = scan(&view, threads, 0, 0);
        assert_eq!((seen, read), (want.clone(), Some(120)), "{threads}");
        assert!(peak <= threads * 4, "{threads}: {peak}");
        // All in the shortest ranges would be 30: the stretches around it are read in long ones.
        assert!(ranges < 26, "{threads}: {ranges}");
    }
}

#[test]
fn a_scan_that_ends_inside_a_dense_stretch_ends_where_one_thread_would() {
    let dir = tempfile::tempdir().unwrap();
    let whole = node(dir.path(), 121, None);
    let other = tempfile::tempdir().unwrap();
    let pruned = node(other.path(), 121, Some(55));
    let down_to = |last: u64| -> Vec<u64> { (last..121).rev().filter(|&v| gives(v)).collect() };
    for threads in 1..6 {
        let (seen, read, ..) = scan(&whole, threads, 0, 55);
        assert_eq!((seen, read), (down_to(55), Some(66)), "stopped, {threads}");
        let (seen, read, ..) = scan(&whole, threads, 55, 0);
        assert_eq!((seen, read), (down_to(56), None), "failed, {threads}");
        let (seen, read, ..) = scan(&pruned, threads, 0, 0);
        assert_eq!((seen, read), (down_to(56), Some(65)), "pruned, {threads}");
    }
}
