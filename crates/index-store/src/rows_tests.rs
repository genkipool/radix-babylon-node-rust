//! A view's reads against the store's: the same rows when it is taken, and still those once
//! more is committed.

use crate::{Batch, Row, Rows, Store, Table, versioned_key};

const T: Table = Table::EntityTx;

/// Every read of [`Rows`], each over rows that `later` changes.
#[derive(Debug, PartialEq)]
struct Read {
    cursor: Option<u64>,
    lookups: Vec<Option<Vec<u8>>>,
    lists: Vec<Vec<Row>>,
    keys: Vec<Vec<Vec<u8>>>,
    nearest: Vec<Option<Row>>,
    versioned: Option<(u64, Vec<u8>)>,
    sought: Option<Row>,
}

fn read(rows: &impl Rows) -> Read {
    let end = versioned_key(b"n", u64::MAX);
    Read {
        cursor: rows.cursor().unwrap(),
        lookups: [1, 2, 3]
            .map(|v| rows.lookup(T, &versioned_key(b"n", v)).unwrap())
            .to_vec(),
        lists: vec![
            rows.scan_prefix(T, b"n").unwrap(),
            rows.rows_from(T, b"n", 10).unwrap(),
            rows.scan_prefix_rev(T, b"n", None, 10).unwrap(),
        ],
        keys: vec![
            rows.keys_before(T, &end, 10).unwrap(),
            rows.keys_between(T, b"n", &end, 10).unwrap(),
            rows.keys_from(T, b"n", 10).unwrap(),
        ],
        nearest: vec![
            rows.last_at_or_before(T, &end).unwrap(),
            rows.first_at_or_after(T, b"n").unwrap(),
        ],
        versioned: rows.last_versioned(T, b"n", 9).unwrap(),
        sought: rows.seeker(T).last_at_or_before(&end).unwrap(),
    }
}

#[test]
fn a_cursor_that_is_not_a_version_is_refused() {
    use crate::store::{CURSOR_KEY, META};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let bad = store.db().put_cf(store.family(META), CURSOR_KEY, [0; 7]);
    bad.unwrap();
    assert!(matches!(store.cursor(), Err(crate::StoreError::BadCursor)));
}

#[test]
fn a_view_keeps_showing_the_rows_and_the_cursor_it_was_taken_at() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut first = Batch::new(1, 2);
    first.put(T, versioned_key(b"n", 1), b"one".to_vec());
    first.put(T, versioned_key(b"n", 2), b"two".to_vec());
    store.commit(&first).unwrap();

    let view = store.view();
    let before = read(&store);
    assert_eq!(before.cursor, Some(2));
    assert_eq!(before.versioned, Some((2, b"two".to_vec())));
    assert_eq!(read(&view), before);

    let mut later = Batch::new(3, 3);
    later.delete(T, versioned_key(b"n", 1));
    later.put(T, versioned_key(b"n", 2), b"changed".to_vec());
    later.put(T, versioned_key(b"n", 3), b"three".to_vec());
    store.commit(&later).unwrap();

    assert_eq!(read(&view), before);
    let after = read(&store);
    assert_eq!(after.cursor, Some(3));
    assert_eq!(after.versioned, Some((3, b"three".to_vec())));
    assert_eq!(read(&store.view()), after);
    assert_eq!(format!("{view:?}"), "View");
}

/// Each bounded read's edges: it starts at its key, itself included, ends before its end, and
/// stops at its limit.
#[test]
fn bounded_reads_start_at_their_key_and_stop_at_their_end_or_limit() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let keys = ["a", "b", "c", "d"].map(|k| k.as_bytes().to_vec());
    let row = |k: &Vec<u8>| (k.clone(), [k, &b"!"[..]].concat());
    let mut batch = Batch::new(1, 1);
    for (key, value) in keys.each_ref().map(row) {
        batch.put(T, key, value);
    }
    store.commit(&batch).unwrap();

    let rows = |from: &[u8], limit| store.rows_from(T, from, limit).unwrap();
    assert_eq!(rows(b"", 9), keys.each_ref().map(row));
    assert_eq!(rows(b"b", 2), [row(&keys[1]), row(&keys[2])]);
    assert_eq!(rows(b"b", 0), []);
    let none: [Vec<u8>; 0] = [];
    assert_eq!(store.keys_from(T, b"b", 9).unwrap(), keys[1..]);
    assert_eq!(store.keys_from(T, b"b", 2).unwrap(), keys[1..3]);
    assert_eq!(store.keys_from(T, b"b", 0).unwrap(), none);
    assert_eq!(store.keys_before(T, b"c", 9).unwrap(), keys[..2]);
    assert_eq!(store.keys_before(T, b"c", 1).unwrap(), keys[..1]);
    assert_eq!(store.keys_between(T, b"b", b"d", 9).unwrap(), keys[1..3]);
    assert_eq!(store.keys_between(T, b"b", b"b", 9).unwrap(), none);
}
