#![allow(clippy::unwrap_used, reason = "test")]

use radixd_index_store::Rows as _;

use super::*;

/// Whatever is held when: an older sighting takes the place of one on disk too.
#[test]
fn an_older_sighting_replaces_the_one_already_written() {
    let row = |key: u8, seen: u8| (Table::RoleBadge, vec![key], vec![seen]);
    for limit in [1, 2, 100] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let mut oldest = Oldest::holding(&store, limit);
        for (key, seen) in [(1, 9), (2, 8), (3, 7), (1, 3)] {
            oldest.add([row(key, seen)]).unwrap();
            assert!(oldest.held.len() < limit);
        }
        oldest.write().unwrap();
        assert_eq!(
            store.scan_prefix(Table::RoleBadge, &[]).unwrap(),
            [(1, 3), (2, 8), (3, 7)].map(|(key, seen)| (vec![key], vec![seen])),
            "holding {limit}"
        );
    }
}
