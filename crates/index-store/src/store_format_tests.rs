use rocksdb::{DB, Options};

use super::*;
use crate::store::CURSOR_KEY;
use crate::{Applied, Batch};

/// A followed store with one row, whose format is then set to `format` (none: taken away).
fn written_as(dir: &std::path::Path, format: Option<&str>) -> Store {
    let store = Store::open(dir, true).unwrap();
    let mut batch = Batch::new(1, 1);
    batch.put(Table::TxFee, b"k".to_vec(), b"v".to_vec());
    assert_eq!(store.commit(&batch), Ok(Applied::Written));
    let meta = store.family(META);
    match format {
        Some(format) => store.db.put_cf(meta, FORMAT_KEY, format).unwrap(),
        None => store.db.delete_cf(meta, FORMAT_KEY).unwrap(),
    }
    store
}

#[test]
fn this_builds_index_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), true).unwrap();
    // Nothing to go on from yet.
    assert_eq!(store.unfollow_other_format(), Ok(false));
    store.commit(&Batch::new(1, 1)).unwrap();
    store.commit(&Batch::new(2, 2)).unwrap();
    drop(store);
    let store = Store::open(dir.path(), true).unwrap();
    assert_eq!(store.unfollow_other_format(), Ok(false));
    assert_eq!(store.cursor(), Ok(Some(2)));
}

#[test]
fn an_index_of_another_format_is_emptied_and_can_be_filled_again() {
    let fewer = format_name().rsplit_once(',').unwrap().0.to_owned();
    let raised = format!(
        "{}:{}",
        FORMAT + 1,
        format_name().split_once(':').unwrap().1
    );
    for format in [None, Some(fewer.as_str()), Some(raised.as_str())] {
        let dir = tempfile::tempdir().unwrap();
        let store = written_as(dir.path(), format);
        assert_eq!(store.unfollow_other_format(), Ok(true), "{format:?}");
        assert_eq!(store.cursor(), Ok(None));
        // Stopped here, the next start finds rows without a cursor, and empties them the same.
        assert_eq!(store.unfollow_other_format(), Ok(false));
        assert_eq!(store.clear_unfollowed(), Ok(true));
        assert_eq!(store.scan_prefix(Table::TxFee, b"").unwrap(), []);
        store.commit(&Batch::new(9, 9)).unwrap();
        assert_eq!(store.unfollow_other_format(), Ok(false));
        assert_eq!(store.cursor(), Ok(Some(9)));
    }
}

#[test]
fn a_table_this_build_does_not_know_neither_stops_it_nor_stays() {
    let dir = tempfile::tempdir().unwrap();
    drop(written_as(dir.path(), Some("2:later")));
    let options = Options::default();
    let mut names = DB::list_cf(&options, dir.path()).unwrap();
    let mut db = DB::open_cf(&options, dir.path(), &names).unwrap();
    db.create_cf("later", &options).unwrap();
    db.put_cf(db.cf_handle("later").unwrap(), b"k", b"v")
        .unwrap();
    drop(db);
    let store = Store::open(dir.path(), true).unwrap();
    assert_eq!(store.unfollow_other_format(), Ok(true));
    assert_eq!(store.clear_unfollowed(), Ok(true));
    store.commit(&Batch::new(1, 1)).unwrap();
    drop(store);
    names.push("later".into());
    let db = DB::open_cf(&options, dir.path(), &names).unwrap();
    let left = db.get_cf(db.cf_handle("later").unwrap(), b"k").unwrap();
    assert_eq!(left, None);
    let cursor = db.get_cf(db.cf_handle(META).unwrap(), CURSOR_KEY).unwrap();
    assert_eq!(cursor, Some(1u64.to_be_bytes().to_vec()));
}
