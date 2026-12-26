//! The node database's own layout checks: an empty node, a version key that is not one, and one
//! that either build of the node wrote.

use super::*;

/// A node database with only `rows` in it.
fn node_with(dir: &Path, rows: &[(&str, Vec<u8>)]) -> NodeDb {
    let mut options = Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    let primary = DB::open_cf(&options, dir.join("node"), FAMILIES).unwrap();
    for (family, key) in rows {
        let cf = primary.cf_handle(family).unwrap();
        primary.put_cf(cf, key, []).unwrap();
    }
    for family in FAMILIES {
        primary
            .flush_cf(primary.cf_handle(family).unwrap())
            .unwrap();
    }
    NodeDb::open_secondary(&dir.join("node"), &dir.join("sec")).unwrap()
}

#[test]
fn an_empty_node_has_no_tip_and_a_short_version_key_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(node_with(dir.path(), &[]).tip().unwrap(), None);
    let dir = tempfile::tempdir().unwrap();
    let view = node_with(dir.path(), &[(IDENTIFIERS, vec![0, 0, 7])]);
    assert!(matches!(view.tip(), Err(SeedFailure::NodeLayout(_))));
}

/// The official node writes every family with RocksDB's default compression, Snappy; the fork
/// writes Zstd over it, so a database may hold both. It has families this does not open, too.
#[test]
fn a_database_written_by_the_official_node_or_by_the_fork_is_read() {
    use rocksdb::{ColumnFamilyDescriptor, DBCompressionType};
    for written in [DBCompressionType::Snappy, DBCompressionType::Zstd] {
        let dir = tempfile::tempdir().unwrap();
        let mut options = Options::default();
        options.create_if_missing(true);
        options.create_missing_column_families(true);
        let written_too = ["ledger_proofs"];
        let families = FAMILIES.into_iter().chain(written_too).map(|name| {
            let mut family = Options::default();
            family.set_compression_type(written);
            ColumnFamilyDescriptor::new(name, family)
        });
        let node = DB::open_cf_descriptors(&options, dir.path().join("node"), families).unwrap();
        // Rows alike enough that their blocks are kept compressed.
        let ancestry = node.cf_handle(ANCESTRY).unwrap();
        for n in 1..=2_000u64 {
            let key = [&[3u8; 30][..], &n.to_be_bytes()].concat();
            node.put_cf(ancestry, key, [7; 30]).unwrap();
        }
        node.flush_cf(ancestry).unwrap();
        let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec"));
        let mut seen = 0;
        let counted = view.unwrap().for_each(ANCESTRY, |_, value| {
            assert_eq!(value, [7; 30]);
            seen += 1;
            Ok(())
        });
        counted.unwrap();
        assert_eq!(seen, 2_000);
    }
}
