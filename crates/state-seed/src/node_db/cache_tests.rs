use rocksdb::{DB, Options};

use super::*;

/// Keys that differ only at their end, so that the file's index holds them whole.
fn key(n: u32) -> Vec<u8> {
    [&[7; 1_000][..], &n.to_be_bytes()].concat()
}

/// On mainnet an index block takes more than a 64th of the cache. Cut into pieces, the cache
/// drops such a block as soon as it is read, and every row reads it again.
#[test]
fn an_index_block_larger_than_a_shard_stays_in_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let mut options = Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    let primary = DB::open_cf(&options, dir.path().join("node"), FAMILIES).unwrap();
    let family = primary.cf_handle(SUBSTATES).unwrap();
    for n in 0..40_000 {
        primary.put_cf(family, key(n), []).unwrap();
    }
    primary.flush_cf(family).unwrap();
    // Out of the first level, whose blocks the view pins.
    let mut whole = rocksdb::CompactOptions::default();
    whole.set_bottommost_level_compaction(rocksdb::BottommostLevelCompaction::Force);
    primary.compact_range_cf_opt(family, None::<&[u8]>, None::<&[u8]>, &whole);
    drop(primary);

    let open = |name: &str, cache| {
        NodeDb::open_secondary_with(&dir.path().join("node"), &dir.path().join(name), cache)
            .unwrap()
    };
    let loaded = open("sec-loaded", None);
    let index = loaded.reader_memory()[0].1;
    let cache = 8 << 20;
    assert!(
        index > cache / 16,
        "the index block takes only {index} bytes"
    );

    let view = open("sec-cached", Some(cache as usize));
    let family = view.family(SUBSTATES).unwrap();
    assert!(view.db.get_cf(family, key(5_000)).unwrap().is_some());
    let used = view
        .db
        .property_int_value_cf(family, "rocksdb.block-cache-usage")
        .unwrap()
        .unwrap();
    assert!(
        used >= index,
        "{used} bytes cached, the index block has {index}"
    );
}
