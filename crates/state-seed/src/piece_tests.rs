#![allow(clippy::unwrap_used, reason = "test")]

use crate::history::write_mint_order;

use radixd_index_store::{Batch, Rows, Store, Table};

#[test]
fn each_resource_s_mints_are_counted_from_one_in_mint_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let (a, b) = ([1u8; 30], [2u8; 30]);
    // nf_mint rows: resource ‖ id → (version, place); keyed by id, not by mint order.
    let rows = [
        (a, b"x", 5, 0),
        (a, b"y", 3, 1),
        (b, b"x", 4, 0),
        (b, b"z", 4, 1),
    ];
    store
        .seed(
            &rows
                .iter()
                .map(|(r, id, v, p)| {
                    (
                        Table::NfMint,
                        [&r[..], &id[..]].concat(),
                        radixd_index_store::first_seen_value(*v, *p),
                    )
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
    write_mint_order(&store).unwrap();
    let order: Vec<(Vec<u8>, u64)> = store
        .scan_prefix(Table::NfMintOrder, &[])
        .unwrap()
        .into_iter()
        .map(|(k, v)| (k, u64::from_be_bytes(v.try_into().unwrap())))
        .collect();
    let key = radixd_index_store::first_seen_order_key;
    assert_eq!(
        order,
        [
            (key(&a, 3, 1, b"y"), 1),
            (key(&a, 5, 0, b"x"), 2),
            (key(&b, 4, 0, b"x"), 1),
            (key(&b, 4, 1, b"z"), 2),
        ]
    );
}

#[test]
fn a_table_read_in_pieces_gives_every_row_once_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    // Keys where one is a prefix of the next: the piece boundary must not skip `ab`.
    let keys: Vec<Vec<u8>> = vec![
        b"a".to_vec(),
        b"ab".to_vec(),
        b"b".to_vec(),
        b"b\0".to_vec(),
        b"c".to_vec(),
    ];
    let mut batch = Batch::new(1, 1);
    for k in &keys {
        batch.put(Table::Parent, k.clone(), vec![1]);
    }
    store.commit(&batch).unwrap();
    for size in [1, 2, 3, 5, 6] {
        let pieces = super::chunked::Pieces {
            store: &store,
            table: Table::Parent,
            from: Some(Vec::new()),
            size,
        };
        let read: Vec<Vec<u8>> = pieces.flat_map(|p| p.unwrap()).map(|(k, _)| k).collect();
        assert_eq!(read, keys, "pieces of {size}");
    }
}

/// A chunk that fills its bytes is written at once, and a store that already follows the ledger
/// refuses it: the seed stops instead of mixing its rows into a followed index.
#[test]
fn a_full_chunk_is_written_at_once_and_refused_by_a_followed_store() {
    use crate::chunked::{CHUNK_BYTES, Chunked};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let big = (Table::NfMint, b"k".to_vec(), vec![0; CHUNK_BYTES]);
    Chunked::new(&store).push(big.clone()).unwrap();
    assert_eq!(
        store.lookup(Table::NfMint, b"k").unwrap().map(|v| v.len()),
        Some(CHUNK_BYTES)
    );
    store.commit(&Batch::new(1, 1)).unwrap();
    assert!(matches!(
        Chunked::new(&store).push(big),
        Err(radixd_index_store::StoreError::AlreadyFollowing { cursor: 1 })
    ));
}

/// As many as the follower keeps: more would be pruned at once, fewer would leave a hole.
#[test]
fn a_seed_marks_the_versions_the_follower_keeps() {
    let marked = crate::SeedLimits::default().markers;
    assert_eq!(marked, Some(8_000_000));
    assert_eq!(marked, Some(radixd_indexer::DEFAULT_ROUND_WINDOW));
}
