#![allow(clippy::unwrap_used, reason = "test")]

use radixd_index_store::Rows as _;

use super::*;

/// Bytes of an entity's address.
const ENTITY: usize = 30;

fn empty() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    (dir, store)
}

/// A badge's and an entity's pair, seen at `version`.
fn asked(badge: u8, entity: u8, version: u64) -> SeedRow {
    let pair = [&[badge; 31][..], &[entity; ENTITY]].concat();
    (Table::RoleBadge, pair, first_seen_value(version, 0))
}

/// Whatever is held when: an older sighting takes the place of one on disk too.
#[test]
fn an_older_sighting_replaces_the_one_already_written() {
    let mut written = Vec::new();
    for limit in [1, 2, 100] {
        let (_dir, store) = empty();
        let reads = BadgeReads {
            roles: true,
            implicit: true,
        };
        let mut badges = Badges {
            reads,
            seen: Oldest::holding(&store, limit),
        };
        for row in [
            asked(1, 1, 9),
            asked(1, 2, 8),
            asked(2, 1, 7),
            asked(1, 1, 3),
        ] {
            let known = Known {
                rows: vec![row],
                no_raw: false,
            };
            badges.add(known).unwrap();
        }
        assert_eq!(badges.finish(true).unwrap(), (3, 0));
        let order = |badge: u8, version, entity: u8, count| {
            let key = first_seen_order_key(&[badge; 31], version, 0, &[entity; ENTITY]);
            (key, u64_value(count))
        };
        assert_eq!(
            store.scan_prefix(Table::RoleBadgeOrder, &[]).unwrap(),
            [order(1, 3, 1, 1), order(1, 8, 2, 2), order(2, 7, 1, 1)]
        );
        written.push(store.scan_prefix(Table::RoleBadge, &[]).unwrap());
    }
    assert!(written.iter().all(|rows| *rows == written[0]));
}

#[test]
fn a_row_that_does_not_read_is_refused() {
    let (_, pair, seen) = asked(1, 1, 5);
    for (key, value) in [(vec![1; ENTITY - 1], seen), (pair, vec![0; 11])] {
        let (_dir, store) = empty();
        store.seed(&[(Table::RoleBadge, key, value)]).unwrap();
        let refused = write_order(&store).unwrap_err();
        assert!(
            matches!(&refused, SeedFailure::Rule(SeedError::Transaction(0, _))),
            "{refused:?}"
        );
    }
    let (_dir, store) = empty();
    let short = (Table::RoleBadgeOrder, vec![1], Vec::new());
    store.seed(&[short]).unwrap();
    let refused = format!("{:?}", write_order(&store).unwrap_err());
    assert!(
        refused.contains("malformed RoleBadgeOrder row"),
        "{refused}"
    );
}
