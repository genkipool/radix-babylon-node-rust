#![allow(clippy::unwrap_used, reason = "test")]

use radixd_index_store::{Store, Table};

use super::{creation_version, seeded_row};
use crate::SeedFailure;
use crate::chunked::Chunked;
use crate::kv_seed::collection::KV;

/// A fresh store holding `rows`.
fn store_with(rows: &[(Table, &[u8], &[u8])]) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut out = Chunked::new(&store);
    for (table, key, value) in rows {
        out.push((*table, key.to_vec(), value.to_vec())).unwrap();
    }
    out.flush().unwrap();
    (dir, store)
}

#[test]
fn a_seeded_row_comes_back_and_a_missing_one_is_a_layout_failure() {
    let (_dir, store) = store_with(&[(KV.tables.key, &[1; 40], &[7, 7])]);
    assert_eq!(seeded_row(&store, &KV, &[1; 40]).unwrap(), [7, 7]);
    let gone = seeded_row(&store, &KV, &[2; 40]);
    assert!(matches!(gone, Err(SeedFailure::NodeLayout(m)) if m.contains("went missing")));
}

#[test]
fn a_creation_version_is_read_and_a_malformed_one_is_a_layout_failure() {
    let (_dir, store) = store_with(&[
        (Table::GlobalEntity, &[1; 30], &9u64.to_be_bytes()),
        (Table::GlobalEntity, &[2; 30], &[0; 3]),
    ]);
    assert_eq!(creation_version(&store, &[1; 30]).unwrap(), Some(9));
    assert_eq!(creation_version(&store, &[3; 30]).unwrap(), None);
    let bad = creation_version(&store, &[2; 30]);
    assert!(matches!(bad, Err(SeedFailure::NodeLayout(m)) if m.contains("malformed")));
}
