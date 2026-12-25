//! The node database's own layout checks: an empty node, a version key that is not one, and the
//! account change index read newest first.

use super::*;

/// A node database with every family (the account change index too) and only `rows` in it.
fn node_with(dir: &Path, rows: &[(&str, Vec<u8>)]) -> NodeDb {
    let mut options = Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    let families = [
        SUBSTATES,
        ANCESTRY,
        IDENTIFIERS,
        RECEIPTS,
        TREE,
        RAW_TRANSACTIONS,
        SUBINTENTS,
        ACCOUNT_CHANGES,
    ];
    let primary = DB::open_cf(&options, dir.join("node"), families).unwrap();
    for (family, key) in rows {
        let cf = primary.cf_handle(family).unwrap();
        primary.put_cf(cf, key, []).unwrap();
    }
    for family in families {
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
    // The account change index is among the families whose memory is reported.
    let names: Vec<_> = view.reader_memory().into_iter().map(|(n, ..)| n).collect();
    assert!(names.contains(&ACCOUNT_CHANGES), "{names:?}");
}

#[test]
fn account_changes_are_read_newest_first_below_a_version_and_bad_keys_refused() {
    let account = [3u8; 30];
    let other = [4u8; 30];
    let key = |a: &[u8], v: u64| [a, &v.to_be_bytes()[..]].concat();
    let dir = tempfile::tempdir().unwrap();
    let view = node_with(
        dir.path(),
        &[
            (ACCOUNT_CHANGES, key(&account, 2)),
            (ACCOUNT_CHANGES, key(&account, 5)),
            (ACCOUNT_CHANGES, key(&account, 9)),
            (ACCOUNT_CHANGES, key(&other, 1)),
            (ACCOUNT_CHANGES, key(&other, 8)),
        ],
    );
    let read = |owner: &[u8], before: u64, stop: Option<u64>| {
        let mut seen = Vec::new();
        view.account_changes_before(owner, before, |v| {
            seen.push(v);
            Ok(Some(v) == stop)
        })
        .unwrap();
        seen
    };
    assert_eq!(read(&account, 9, None), [5, 2]);
    assert_eq!(read(&account, 10, None), [9, 5, 2]);
    assert_eq!(read(&account, 10, Some(5)), [9, 5]);
    // Another account's changes are not read, nor anything before version 0.
    assert_eq!(read(&other, 3, None), [1]);
    assert!(read(&account, 0, None).is_empty());
    assert!(read(&[2u8; 30], 100, None).is_empty());
    // A key that is the account and not a version (9 bytes, sorting below the start) is refused.
    let dir = tempfile::tempdir().unwrap();
    let view = node_with(
        dir.path(),
        &[(
            ACCOUNT_CHANGES,
            [&account[..], &[0, 0, 0, 0, 0, 0, 0, 1, 5]].concat(),
        )],
    );
    let refused = view.account_changes_before(&account, 100, |_| Ok(false));
    assert!(
        matches!(refused, Err(SeedFailure::NodeLayout(_))),
        "{refused:?}"
    );
}

/// The official node writes every family with RocksDB's default compression, Snappy; the fork
/// writes Zstd over it, so a database may hold both.
#[test]
fn a_database_written_by_the_official_node_or_by_the_fork_is_read() {
    use rocksdb::{ColumnFamilyDescriptor, DBCompressionType};
    for written in [DBCompressionType::Snappy, DBCompressionType::Zstd] {
        let dir = tempfile::tempdir().unwrap();
        let mut options = Options::default();
        options.create_if_missing(true);
        options.create_missing_column_families(true);
        let families = [
            SUBSTATES,
            ANCESTRY,
            IDENTIFIERS,
            RECEIPTS,
            TREE,
            RAW_TRANSACTIONS,
            SUBINTENTS,
            ACCOUNT_CHANGES,
        ]
        .map(|name| {
            let mut family = Options::default();
            family.set_compression_type(written);
            ColumnFamilyDescriptor::new(name, family)
        });
        let node = DB::open_cf_descriptors(&options, dir.path().join("node"), families).unwrap();
        // Rows alike enough that their blocks are kept compressed.
        let account = [3u8; 30];
        let changes = node.cf_handle(ACCOUNT_CHANGES).unwrap();
        for version in 1..=2_000u64 {
            let key = [&account[..], &version.to_be_bytes()].concat();
            node.put_cf(changes, key, []).unwrap();
        }
        node.flush_cf(changes).unwrap();
        let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec"));
        let mut seen = 0;
        view.unwrap()
            .account_changes_before(&account, 3_000, |_| {
                seen += 1;
                Ok(false)
            })
            .unwrap();
        assert_eq!(seen, 2_000);
    }
}
