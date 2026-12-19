#![allow(clippy::unwrap_used, reason = "test")]

use radixd_index_store::Store;

use super::{Dating, write_entry};
use crate::SeedFailure;
use crate::chunked::Chunked;
use crate::kv_seed::collection::KV;
use crate::kv_seed::{Dated, HEAD};
use crate::pending::Spill;

#[test]
fn a_dating_comes_back_from_its_bytes_and_bad_bytes_are_refused() {
    for last in [None, Some(7)] {
        for first in [None, Some((3, 9))] {
            let d = Dating {
                leaf: 11,
                last,
                first,
            };
            let back = Dating::from_bytes(&d.to_bytes()).unwrap();
            assert_eq!(
                (back.leaf, back.last, back.first),
                (d.leaf, d.last, d.first)
            );
        }
    }
    let leaf = 11u64.to_be_bytes();
    for bad in [
        &leaf[..7],
        &leaf[..],
        &[&leaf[..], &[2]].concat()[..],
        &[&leaf[..], &[1, 0]].concat()[..],
        &[&leaf[..], &[0]].concat()[..],
        &[&leaf[..], &[0, 2]].concat()[..],
        &[&leaf[..], &[0, 1, 0, 0]].concat()[..],
    ] {
        assert!(Dating::from_bytes(bad).is_none(), "{bad:?}");
    }
}

/// Writes one entry into a fresh store and gives back the outcome and the tally.
fn write_one(key: &[u8], provisional: &[u8], dating: Dating) -> (Result<(), SeedFailure>, Dated) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut out = Chunked::new(&store);
    let mut tally = Dated::default();
    let result = write_entry(&KV, key, provisional, dating, &mut out, &mut tally);
    (result, tally)
}

const UNDATED: Dating = Dating {
    leaf: 5,
    last: None,
    first: None,
};

#[test]
fn a_value_shorter_than_its_head_is_a_layout_failure() {
    let (result, _) = write_one(&[1; 40], &[0; HEAD - 1], UNDATED);
    assert!(matches!(result, Err(SeedFailure::NodeLayout(m)) if m.contains("malformed")));
}

#[test]
fn a_key_too_short_for_a_node_is_a_layout_failure() {
    let (result, _) = write_one(&[1; 29], &[0; HEAD + 3], UNDATED);
    assert!(
        matches!(result, Err(SeedFailure::NodeLayout(m)) if m.contains("not a node and a key"))
    );
}

#[test]
fn an_undated_entry_falls_back_to_its_leaf_with_place_unknown() {
    let (result, tally) = write_one(&[1; 40], &[0; HEAD + 3], UNDATED);
    result.unwrap();
    assert_eq!(
        (tally.versions_unverifiable, tally.first_seen_unknown),
        (1, 1)
    );
}

#[test]
fn a_store_that_refuses_the_order_row_fails_the_entry() {
    use crate::chunked::CHUNK;
    use radixd_index_store::{Batch, StoreError, Table};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut out = Chunked::new(&store);
    // Two rows short of a chunk: the key row fills it to one short, the order row flushes it.
    for i in 0..CHUNK - 2 {
        out.push((Table::NfMint, i.to_be_bytes().to_vec(), Vec::new()))
            .unwrap();
    }
    store.commit(&Batch::new(1, 1)).unwrap();
    let result = write_entry(
        &KV,
        &[1; 40],
        &[0; HEAD + 3],
        UNDATED,
        &mut out,
        &mut Dated::default(),
    );
    assert!(matches!(
        result,
        Err(SeedFailure::Store(StoreError::AlreadyFollowing {
            cursor: 1
        }))
    ));
}
