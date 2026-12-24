#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::data::scrypto::scrypto_encode;
use radix_common::prelude::{EntityType, NonFungibleLocalId};
use radix_common::types::NodeId;
use radixd_index_store::{Store, Table, first_seen_order_key, versioned_key};

use super::{minted_count, minted_page};
use crate::fungibles::FungiblesError;

fn resource(n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = EntityType::GlobalNonFungibleResourceManager as u8;
    NodeId(bytes)
}

/// `a` minted #5 and #2 at 10 (in that order), #9 at 12 and #1 at 15; `b` (after it) #7 at 11,
/// and `before` (sorting before `a`) #3 at 5.
fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let id = |n| scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap();
    let mut rows = Vec::new();
    for (r, mints) in [
        (
            resource(3),
            vec![(10, 0, 5), (10, 1, 2), (12, 0, 9), (15, 3, 1)],
        ),
        (resource(4), vec![(11, 0, 7)]),
        (resource(1), vec![(5, 0, 3)]),
    ] {
        for (count, (version, place, n)) in (1u64..).zip(mints) {
            rows.push((
                Table::NfMintOrder,
                first_seen_order_key(r.as_bytes(), version, place, &id(n)),
                count.to_be_bytes().to_vec(),
            ));
        }
    }
    store.seed(&rows).unwrap();
    (dir, store)
}

fn strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_resource_s_ids_come_in_mint_order_up_to_the_version_with_its_total_then() {
    let (_dir, store) = store();
    let a = resource(3);
    let (total, ids, next) = minted_page(&store.view(), &a, 20, (None, 100)).unwrap();
    assert_eq!((total, next), (4, None));
    assert_eq!(ids, strings(&["#5#", "#2#", "#9#", "#1#"]));
    // At 12: the mint at 15 is not there yet, nor counted.
    let (total, ids, _) = minted_page(&store.view(), &a, 12, (None, 100)).unwrap();
    assert_eq!((total, ids), (3, strings(&["#5#", "#2#", "#9#"])));
    // Before any mint: an empty page counts nothing.
    assert_eq!(
        minted_page(&store.view(), &a, 9, (None, 100)).unwrap(),
        (0, vec![], None)
    );
    assert_eq!(minted_count(&store.view(), &a, 11).unwrap(), 2);
    assert_eq!(minted_count(&store.view(), &resource(9), 99).unwrap(), 0);
    assert_eq!(minted_count(&store.view(), &resource(2), 99).unwrap(), 0);
}

#[test]
fn a_page_s_cursor_starts_the_next_at_the_id_after_it() {
    let (_dir, store) = store();
    let a = resource(3);
    let (total, ids, next) = minted_page(&store.view(), &a, 20, (None, 2)).unwrap();
    assert_eq!((total, ids), (4, strings(&["#5#", "#2#"])));
    let next = next.unwrap();
    let (total, ids, last) = minted_page(&store.view(), &a, 20, (Some(&next), 2)).unwrap();
    assert_eq!((total, ids, last), (4, strings(&["#9#", "#1#"]), None));
    // A cursor read at a version before its id: an empty page, which counts nothing (as the
    // Gateway's, whose total comes with the page's rows).
    assert_eq!(
        minted_page(&store.view(), &a, 11, (Some(&next), 2)).unwrap(),
        (0, vec![], None)
    );
    // A full last page at the version has no cursor: the next id is later.
    let (_, ids, next) = minted_page(&store.view(), &a, 12, (Some(&next), 1)).unwrap();
    assert_eq!((ids, next), (strings(&["#9#"]), None));
    for bad in ["zz", "", "00", "AAAA"] {
        // Not one of this route's: the first page.
        assert_eq!(
            minted_page(&store.view(), &a, 20, (Some(bad), 2)).unwrap(),
            minted_page(&store.view(), &a, 20, (None, 2)).unwrap()
        );
    }
}

#[test]
fn a_count_that_is_not_eight_bytes_is_a_bad_row_naming_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let r = resource(3);
    let key = first_seen_order_key(r.as_bytes(), 10, 0, &[1]);
    store.seed(&[(Table::NfMintOrder, key, vec![7])]).unwrap();
    assert_eq!(
        minted_count(&store.view(), &r, 20),
        Err(FungiblesError::BadRow(hex::encode(versioned_key(
            r.as_bytes(),
            10
        ))))
    );
}
