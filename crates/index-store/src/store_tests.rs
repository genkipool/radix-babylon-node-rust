use super::{Applied, Store, StoreError};
use crate::{Batch, Rows, Table};

fn batch(first: u64, last: u64, writes: &[(&str, &str)]) -> Batch {
    let mut b = Batch::new(first, last);
    for (k, v) in writes {
        b.put(Table::TxFee, k.as_bytes().to_vec(), v.as_bytes().to_vec());
    }
    b
}

fn all(store: &Store) -> Vec<crate::Row> {
    store.scan_prefix(Table::TxFee, b"").unwrap()
}

#[test]
fn a_batch_and_the_cursor_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    {
        let s = Store::open(dir.path(), true).unwrap();
        assert_eq!(s.cursor(), Ok(None));
        assert_eq!(
            s.commit(&batch(5, 7, &[("a", "1"), ("b", "2")])),
            Ok(Applied::Written)
        );
    }
    let s = Store::open(dir.path(), true).unwrap();
    assert_eq!(s.cursor(), Ok(Some(7)));
    assert_eq!(s.lookup(Table::TxFee, b"a"), Ok(Some(b"1".to_vec())));
    assert_eq!(s.lookup(Table::EntityTx, b"a"), Ok(None));
}

#[test]
fn replaying_a_stretch_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    let (one, two) = (
        batch(1, 3, &[("a", "1")]),
        batch(4, 4, &[("a", "2"), ("c", "3")]),
    );
    s.commit(&one).unwrap();
    s.commit(&two).unwrap();
    let before = all(&s);
    assert_eq!(s.commit(&one), Ok(Applied::AlreadyApplied));
    assert_eq!(s.commit(&two), Ok(Applied::AlreadyApplied));
    assert_eq!(all(&s), before);
    assert_eq!(s.cursor(), Ok(Some(4)));
}

#[test]
fn gaps_and_partial_overlaps_are_refused_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    s.commit(&batch(1, 3, &[("a", "1")])).unwrap();
    assert_eq!(
        s.commit(&batch(5, 6, &[("x", "9")])),
        Err(StoreError::Gap {
            cursor: 3,
            first: 5
        })
    );
    assert_eq!(
        s.commit(&batch(3, 6, &[("x", "9")])),
        Err(StoreError::Overlap {
            cursor: 3,
            first: 3,
            last: 6
        })
    );
    assert_eq!(s.lookup(Table::TxFee, b"x"), Ok(None));
    assert_eq!(s.cursor(), Ok(Some(3)));
}

#[test]
fn deletes_and_last_put_wins_within_a_batch() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    s.commit(&batch(1, 1, &[("a", "1"), ("b", "1")])).unwrap();
    let mut b = batch(2, 2, &[("c", "1"), ("c", "2")]);
    b.delete(Table::TxFee, b"a".to_vec());
    assert_eq!(b.len(), 3);
    s.commit(&b).unwrap();
    assert_eq!(
        all(&s),
        vec![
            (b"b".to_vec(), b"1".to_vec()),
            (b"c".to_vec(), b"2".to_vec())
        ]
    );
}

#[test]
fn a_delete_after_a_put_of_the_same_key_wins_and_so_does_a_put_after_a_delete() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    s.commit(&batch(1, 1, &[("a", "1")])).unwrap();
    let mut b = batch(2, 2, &[("a", "2"), ("b", "1")]);
    b.delete(Table::TxFee, b"a".to_vec());
    b.delete(Table::TxFee, b"b".to_vec());
    b.put(Table::TxFee, b"b".to_vec(), b"3".to_vec());
    s.commit(&b).unwrap();
    assert_eq!(all(&s), vec![(b"b".to_vec(), b"3".to_vec())]);
}

#[test]
fn a_prefix_scan_stops_at_the_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    s.commit(&batch(
        1,
        1,
        &[("ab1", ""), ("ab2", ""), ("ac", ""), ("a", "")],
    ))
    .unwrap();
    let keys: Vec<Vec<u8>> = s
        .scan_prefix(Table::TxFee, b"ab")
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(keys, vec![b"ab1".to_vec(), b"ab2".to_vec()]);
}

#[test]
#[should_panic(expected = "a batch covers")]
fn an_empty_range_is_a_bug() {
    let _ = Batch::new(5, 4);
}

#[test]
fn table_sizes_count_what_was_written_and_only_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    s.commit(&batch(1, 1, &[("a", "1"), ("b", "2"), ("c", "3")]))
        .unwrap();
    let (keys, _, in_memory) = s.table_size(Table::TxFee).unwrap();
    assert_eq!(keys, 3);
    assert!(in_memory > 0);
    assert_eq!(s.table_size(Table::EntityTx).unwrap().0, 0);
}

#[test]
fn seed_rows_go_in_before_the_cursor_and_never_after() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), true).unwrap();
    let rows = vec![(Table::VaultBalance, b"v".to_vec(), b"9".to_vec())];
    assert_eq!(s.seed(&rows), Ok(()));
    // Running the seed again (a seed cut short) changes nothing.
    assert_eq!(s.seed(&rows), Ok(()));
    assert_eq!(s.cursor(), Ok(None));
    assert_eq!(s.lookup(Table::VaultBalance, b"v"), Ok(Some(b"9".to_vec())));
    assert_eq!(s.commit(&batch(40, 40, &[])), Ok(Applied::Written));
    assert_eq!(
        s.seed(&[(Table::VaultBalance, b"v".to_vec(), b"1".to_vec())]),
        Err(StoreError::AlreadyFollowing { cursor: 40 })
    );
    assert_eq!(s.lookup(Table::VaultBalance, b"v"), Ok(Some(b"9".to_vec())));
}

#[test]
fn seed_scratch_rows_are_deleted_and_cleared_only_before_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    let rows = vec![
        (Table::SeedPending, b"\x01a".to_vec(), b"1".to_vec()),
        (Table::SeedPending, b"\x01b".to_vec(), b"2".to_vec()),
        (Table::SeedPending, b"\x02a".to_vec(), b"3".to_vec()),
    ];
    s.seed(&rows).unwrap();
    assert_eq!(
        s.seed_delete(&[(Table::SeedPending, b"\x01a".to_vec())]),
        Ok(())
    );
    assert_eq!(s.lookup(Table::SeedPending, b"\x01a"), Ok(None));
    assert_eq!(s.seed_clear(Table::SeedPending, b"\x01"), Ok(()));
    assert_eq!(s.lookup(Table::SeedPending, b"\x01b"), Ok(None));
    assert_eq!(
        s.lookup(Table::SeedPending, b"\x02a"),
        Ok(Some(b"3".to_vec()))
    );
    s.commit(&batch(40, 40, &[])).unwrap();
    assert_eq!(
        s.seed_delete(&[(Table::SeedPending, b"\x02a".to_vec())]),
        Err(StoreError::AlreadyFollowing { cursor: 40 })
    );
    assert_eq!(
        s.seed_clear(Table::SeedPending, b"\x02"),
        Err(StoreError::AlreadyFollowing { cursor: 40 })
    );
    assert_eq!(
        s.lookup(Table::SeedPending, b"\x02a"),
        Ok(Some(b"3".to_vec()))
    );
}

#[test]
fn seed_moves_take_a_row_to_its_new_key_once_and_never_after_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    s.seed(&[(Table::NfData, b"id9".to_vec(), b"x".to_vec())])
        .unwrap();
    let moves = [(Table::NfData, b"id9".to_vec(), b"id3".to_vec())];
    assert_eq!(s.seed_moves(&moves), Ok(()));
    assert_eq!(s.lookup(Table::NfData, b"id9"), Ok(None));
    assert_eq!(s.lookup(Table::NfData, b"id3"), Ok(Some(b"x".to_vec())));
    // Again (a seed cut short): the row is not at `from`, nothing changes.
    assert_eq!(s.seed_moves(&moves), Ok(()));
    assert_eq!(s.lookup(Table::NfData, b"id3"), Ok(Some(b"x".to_vec())));
    s.commit(&batch(40, 40, &[])).unwrap();
    let back = [(Table::NfData, b"id3".to_vec(), b"id9".to_vec())];
    assert_eq!(
        s.seed_moves(&back),
        Err(StoreError::AlreadyFollowing { cursor: 40 })
    );
    assert_eq!(s.lookup(Table::NfData, b"id3"), Ok(Some(b"x".to_vec())));
}

#[test]
fn seeks_find_the_nearest_row_on_each_side() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    let mut b = Batch::new(1, 1);
    for v in [10u64, 20, 30] {
        b.put(Table::Round, v.to_be_bytes().to_vec(), vec![v as u8]);
    }
    s.commit(&b).unwrap();
    let at_or_before = |v: u64| {
        s.last_at_or_before(Table::Round, &v.to_be_bytes())
            .unwrap()
            .map(|(_, value)| value[0])
    };
    let at_or_after = |v: u64| {
        s.first_at_or_after(Table::Round, &v.to_be_bytes())
            .unwrap()
            .map(|(_, value)| value[0])
    };
    assert_eq!(
        [
            at_or_before(9),
            at_or_before(10),
            at_or_before(25),
            at_or_before(99)
        ],
        [None, Some(10), Some(20), Some(30)]
    );
    assert_eq!(
        [
            at_or_after(0),
            at_or_after(10),
            at_or_after(25),
            at_or_after(31)
        ],
        [Some(10), Some(10), Some(30), None]
    );
    // Another table's rows are not seen.
    assert_eq!(
        s.last_at_or_before(Table::TxFee, &99u64.to_be_bytes())
            .unwrap(),
        None
    );
}

#[test]
fn one_seeker_answers_every_lookup_as_a_fresh_seek_would_and_keeps_its_view() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    let mut b = Batch::new(1, 1);
    for v in [10u64, 20, 30] {
        b.put(Table::Round, v.to_be_bytes().to_vec(), vec![v as u8]);
    }
    b.put(Table::TxFee, 5u64.to_be_bytes().to_vec(), vec![5]);
    s.commit(&b).unwrap();
    let mut seeker = s.seeker(Table::Round);
    // Its debug form names it and shows no rows.
    assert_eq!(format!("{seeker:?}"), "Seeker");
    // Any order, before the first row too (which leaves the iterator past the start).
    for v in [99u64, 9, 25, 10, 0, 30, 15, 31, 9, 20] {
        let key = v.to_be_bytes();
        assert_eq!(
            seeker.last_at_or_before(&key).unwrap(),
            s.last_at_or_before(Table::Round, &key).unwrap(),
            "at {v}"
        );
    }
    // Another table's rows are not seen.
    assert_eq!(seeker.last_at_or_before(&6u64.to_be_bytes()).unwrap(), None);
    // Rows written after the seeker was made are not seen by it; a new one sees them.
    let mut later = Batch::new(2, 2);
    later.put(Table::Round, 40u64.to_be_bytes().to_vec(), vec![40]);
    s.commit(&later).unwrap();
    let last = |sk: &mut crate::Seeker<'_>| {
        sk.last_at_or_before(&99u64.to_be_bytes())
            .unwrap()
            .map(|(_, v)| v[0])
    };
    assert_eq!(last(&mut seeker), Some(30));
    assert_eq!(last(&mut s.seeker(Table::Round)), Some(40));
}

#[test]
fn a_prefix_reads_backwards_from_a_bound_up_to_a_limit() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), false).unwrap();
    let mut b = Batch::new(1, 1);
    for (prefix, n) in [(1u8, 1u8), (2, 1), (2, 2), (2, 3), (3, 1)] {
        b.put(Table::NfOrder, vec![prefix, n], vec![n]);
    }
    s.commit(&b).unwrap();
    let read = |from: Option<&[u8]>, limit| {
        s.scan_prefix_rev(Table::NfOrder, &[2], from, limit)
            .unwrap()
            .into_iter()
            .map(|(k, _)| k[1])
            .collect::<Vec<_>>()
    };
    assert_eq!(read(None, 10), vec![3, 2, 1]);
    assert_eq!(read(None, 2), vec![3, 2]);
    assert_eq!(read(Some(&[2, 2]), 10), vec![2, 1]);
    assert_eq!(read(Some(&[2, 0]), 10), Vec::<u8>::new());
    assert_eq!(read(None, 0), Vec::<u8>::new());
}

#[test]
fn a_kv_entry_value_reads_back_with_its_value_and_lock() {
    use crate::{decode_kv_entry, kv_entry_value};
    for (value, locked) in [
        (Some(&[0x5c, 1][..]), false),
        (Some(&[][..]), true),
        (None, false),
        (None, true),
    ] {
        assert_eq!(
            decode_kv_entry(&kv_entry_value(value, locked)),
            Some((value, locked))
        );
    }
    assert_eq!(kv_entry_value(Some(&[7]), true), [3, 7]);
    // Empty, an unknown flag, or bytes after an empty entry: malformed.
    assert_eq!(decode_kv_entry(&[]), None);
    assert_eq!(decode_kv_entry(&[4]), None);
    assert_eq!(decode_kv_entry(&[0, 1]), None);
    assert_eq!(decode_kv_entry(&[2, 1]), None);
}

#[test]
fn memtables_and_write_ahead_logs_have_one_budget_for_all_families() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    // RocksDB writes the options it opened with: the budgets must be there, not the defaults (0).
    let options = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("OPTIONS-"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .max_by_key(String::len)
        .unwrap();
    assert!(options.contains(&format!("db_write_buffer_size={}", super::MEMTABLE_BUDGET)));
    assert!(options.contains(&format!("max_total_wal_size={}", super::WAL_BUDGET)));

    let empty = store.memtable_bytes().unwrap();
    let value = "v".repeat(4096);
    store
        .commit(&batch(1, 1, &[("a", value.as_str())]))
        .unwrap();
    let written = store.memtable_bytes().unwrap();
    // The 4 KiB just written is in a memtable, and counted.
    assert!(written >= empty + 4096, "{empty} -> {written}");
}

#[test]
fn rows_left_without_a_cursor_are_all_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), true).unwrap();
    assert_eq!(s.clear_unfollowed(), Ok(false));
    let rows = [
        (Table::TxFee, b"a".to_vec(), b"1".to_vec()),
        (Table::TxFee, b"z".to_vec(), b"2".to_vec()),
        (Table::VaultBalance, vec![0xff; 40], b"3".to_vec()),
    ];
    s.seed(&rows).unwrap();
    assert_eq!(s.clear_unfollowed(), Ok(true));
    assert_eq!(all(&s), []);
    assert_eq!(s.scan_prefix(Table::VaultBalance, b"").unwrap(), []);
    // A seed after it starts from nothing and can still end with a cursor.
    s.seed(&rows[..1]).unwrap();
    assert_eq!(s.commit(&batch(7, 7, &[])), Ok(Applied::Written));
    assert_eq!(all(&s), [(b"a".to_vec(), b"1".to_vec())]);
}

#[test]
fn a_followed_store_is_never_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path(), true).unwrap();
    s.commit(&batch(1, 1, &[("k", "v")])).unwrap();
    assert_eq!(
        s.clear_unfollowed(),
        Err(StoreError::AlreadyFollowing { cursor: 1 })
    );
    assert_eq!(all(&s), [(b"k".to_vec(), b"v".to_vec())]);
}
