#![allow(clippy::unwrap_used, reason = "test")]

use radixd_index_store::{Rows, Store, Table};

use super::{Budget, Pending, PendingTag, Spill};
use crate::SeedFailure;
use crate::history::VersionedBalance;
use crate::verify_versions::LocationPending;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (Store::open(dir.path(), false).unwrap(), dir)
}

fn round_trip<V: Spill + PartialEq + std::fmt::Debug>(value: V) {
    assert_eq!(V::from_bytes(&value.to_bytes()), Some(value));
}

#[test]
fn values_come_back_from_their_bytes_and_bad_bytes_are_refused() {
    round_trip(());
    round_trip(7u64);
    round_trip::<VersionedBalance>((9, [3; 24]));
    assert_eq!(<()>::from_bytes(&[0]), None);
    assert_eq!(u64::from_bytes(&[0; 7]), None);
    assert_eq!(VersionedBalance::from_bytes(&[0; 7]), None);
    assert_eq!(VersionedBalance::from_bytes(&[0; 31]), None);
    for vault in [None, Some([4; 30])] {
        let row = LocationPending(5, (b"resource-and-id".to_vec(), vault));
        let back = LocationPending::from_bytes(&row.to_bytes()).unwrap();
        assert_eq!((back.0, back.1), (row.0, row.1));
    }
    for bad in [
        &[0u8; 7][..],
        &[0; 8],
        &[0, 0, 0, 0, 0, 0, 0, 0, 2],
        &[0; 30],
    ] {
        let tagged = bad.len() == 30;
        let bad = if tagged {
            // Says a vault follows, but only 21 bytes do.
            [&[0u8; 8][..], &[1], &bad[..21]].concat()
        } else {
            bad.to_vec()
        };
        assert!(LocationPending::from_bytes(&bad).is_none(), "{bad:?}");
    }
}

#[test]
fn entries_past_the_budget_wait_on_disk_and_come_back_in_key_order() {
    let (store, _dir) = store();
    // Room for one entry of a 1-byte key: the others go to disk.
    let one = 1 + size_of::<u64>() + super::ENTRY_OVERHEAD;
    let budget = Budget::new(one);
    let mut pending = Pending::new(&store, &budget, PendingTag::Balance)
        .unwrap()
        .with_piece(2);
    for (key, value) in [(b"c", 3u64), (b"a", 1), (b"e", 5), (b"b", 2), (b"d", 4)] {
        pending.insert(key.to_vec(), value).unwrap();
    }
    assert_eq!(pending.len(), 5);
    assert_eq!(pending.update(b"e", |v| *v).unwrap(), Some(5));
    assert_eq!(pending.update(b"z", |v| *v).unwrap(), None);
    // A change on disk is written back; one that changes nothing is not needed.
    pending.update(b"e", |v| *v += 10).unwrap();
    pending.update(b"e", |_| ()).unwrap();
    assert_eq!(pending.update(b"e", |v| *v).unwrap(), Some(15));
    // Taken out of memory, the budget comes back for the next entry.
    assert_eq!(pending.remove(b"c").unwrap(), Some(3));
    assert_eq!(pending.remove(b"c").unwrap(), None);
    pending.insert(b"f".to_vec(), 6).unwrap();
    assert_eq!(pending.remove(b"a").unwrap(), Some(1));
    let mut seen = Vec::new();
    pending
        .for_each(|k, v| {
            seen.push((k.to_vec(), *v));
            Ok(())
        })
        .unwrap();
    // Memory (f) first, then disk in key order, read two rows at a time.
    let expected = [(b"f", 6), (b"b", 2), (b"d", 4), (b"e", 15)].map(|(k, v)| (k.to_vec(), v));
    assert_eq!(seen, expected);
    let mut drained = Vec::new();
    pending
        .drain(|k, v| {
            drained.push((k, v));
            Ok(())
        })
        .unwrap();
    assert_eq!(drained, expected);
    assert_eq!(pending.len(), 0);
    assert_eq!(store.scan_prefix(Table::SeedPending, &[]).unwrap(), []);
}

#[test]
fn a_walk_over_disk_stops_at_the_next_maps_rows() {
    let (store, _dir) = store();
    let budget = Budget::new(0);
    let mut first = Pending::<u64>::new(&store, &budget, PendingTag::MintData).unwrap();
    let mut next = Pending::<u64>::new(&store, &budget, PendingTag::Balance).unwrap();
    first.insert(vec![1], 1).unwrap();
    next.insert(vec![1], 9).unwrap();
    next.insert(vec![2], 8).unwrap();
    // Both on disk, the next map's rows right after this one's in the same piece.
    let _ = next.update(&[1], |v| *v).unwrap();
    let mut seen = Vec::new();
    first
        .for_each(|key, value| {
            seen.push((key.to_vec(), *value));
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, [(vec![1], 1)]);
}

#[test]
fn a_map_opens_without_what_a_cut_short_seed_left_under_its_tag() {
    let (store, _dir) = store();
    let left = |tag: u8| (Table::SeedPending, vec![tag, 1], 9u64.to_bytes());
    store.seed(&[left(3), left(4)]).unwrap();
    let budget = Budget::new(0);
    let mut pending = Pending::<u64>::new(&store, &budget, PendingTag::MintData).unwrap();
    pending.insert(vec![2], 2).unwrap();
    // The row left under tag 3 is gone; tag 4's is another map's and stays.
    assert_eq!(pending.update(&[1], |v| *v).unwrap(), None);
    assert_eq!(pending.update(&[2], |v| *v).unwrap(), Some(2));
    let rows = store.scan_prefix(Table::SeedPending, &[]).unwrap();
    assert_eq!(
        rows,
        [(vec![3, 2], 2u64.to_bytes()), (vec![4, 1], 9u64.to_bytes())]
    );
    pending.clear().unwrap();
    assert_eq!(
        store.scan_prefix(Table::SeedPending, &[]).unwrap(),
        [(vec![4, 1], 9u64.to_bytes())]
    );
}

#[test]
fn a_malformed_row_on_disk_stops_the_seed() {
    let (store, _dir) = store();
    let budget = Budget::new(0);
    let mut pending = Pending::<u64>::new(&store, &budget, PendingTag::DatingKv).unwrap();
    pending.insert(vec![1], 1).unwrap();
    // A read writes the buffered row out first; then the row goes bad.
    assert_eq!(pending.update(&[9], |_| ()).unwrap(), None);
    store
        .seed(&[(
            Table::SeedPending,
            vec![PendingTag::DatingKv as u8, 1],
            vec![0; 3],
        )])
        .unwrap();
    let bad =
        |e: SeedFailure| matches!(e, SeedFailure::NodeLayout(m) if m.contains("seed_pending"));
    assert!(bad(pending.update(&[1], |_| ()).unwrap_err()));
    assert!(bad(pending.for_each(|_, _| Ok(())).unwrap_err()));
}

#[test]
fn spilled_rows_are_written_a_chunk_at_a_time() {
    let (store, _dir) = store();
    let budget = Budget::new(0);
    let mut pending = Pending::<u64>::new(&store, &budget, PendingTag::DatingMetadata).unwrap();
    let n = super::SPILL_CHUNK as u64 + 1;
    for i in 0..n {
        pending.insert(i.to_be_bytes().to_vec(), i).unwrap();
    }
    // One full chunk is already in the table before anything reads it.
    let written = store
        .scan_prefix(Table::SeedPending, &[PendingTag::DatingMetadata as u8])
        .unwrap()
        .len();
    assert_eq!(written, super::SPILL_CHUNK);
    assert_eq!(
        pending.update(&(n - 1).to_be_bytes(), |v| *v).unwrap(),
        Some(n - 1)
    );
    assert_eq!(pending.len(), n);
}
