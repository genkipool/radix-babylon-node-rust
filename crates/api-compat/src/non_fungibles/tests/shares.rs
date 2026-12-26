//! How many parts an answer's read of ids is shared in: the Gateway's queries bring one row past
//! each page, and what it brings counts though it is not listed (asked of mainnet's Gateway).

use super::*;

/// An account's vaults: `vaults` of each resource, the resources newest first.
fn rows(owner: u16, vaults: &[usize]) -> Vec<VaultRow> {
    let numbered = |kind, n: usize| {
        let mut id = node(kind, 0).0;
        id[1..3].copy_from_slice(&owner.to_be_bytes());
        id[3..11].copy_from_slice(&(n as u64).to_be_bytes());
        NodeId(id)
    };
    let mut place = 1_000_000;
    let mut rows = Vec::new();
    for (r, count) in vaults.iter().enumerate() {
        for _ in 0..*count {
            place -= 1;
            rows.push(VaultRow {
                resource: numbered(EntityType::GlobalNonFungibleResourceManager, r),
                vault: numbered(EntityType::InternalNonFungibleVault, rows.len()),
                created: (place, 0),
                amount: Decimal::ONE,
                last_updated: place,
            });
        }
    }
    rows
}

fn page(rows: &[VaultRow], per_vault: bool) -> crate::model::NonFungiblesPage {
    let request = NonFungiblesRequest {
        address: "account",
        per_vault,
        cursor: None,
    };
    non_fungibles_page(rows.to_vec(), &enc(), state(), &request).unwrap()
}

/// 100 resources, the first with `first` vaults and the others with one, and then `more`.
fn hundred_and(first: usize, more: &[usize]) -> Vec<usize> {
    [&[first][..], &[1; 99], more].concat()
}

#[test]
fn the_rows_past_each_page_take_their_share() {
    for (vaults, shares, of_many) in [
        (vec![], 0, 0),
        (vec![2, 3], 5, 5),
        (vec![100, 1], 101, 101),
        // The row that tells there are more vaults, one of each resource; of many, one in all.
        (vec![101, 1], 102, 102),
        (vec![101, 250], 202, 201),
        // The resource the next page starts at, and not the ones after it.
        (hundred_and(1, &[]), 100, 100),
        (hundred_and(1, &[4, 7]), 104, 104),
        (hundred_and(1, &[100]), 200, 200),
        (hundred_and(1, &[101]), 201, 201),
        (hundred_and(101, &[250]), 301, 300),
    ] {
        let page = page(&rows(1, &vaults), true);
        assert_eq!(id_shares(&page), shares, "{vaults:?}");
        let alone = id_shares_of_many([&page].into_iter(), [].into_iter());
        assert_eq!(alone, of_many, "{vaults:?}");
    }
    let global = page(&rows(1, &hundred_and(101, &[250])), false);
    assert!(global.next_cursor.is_some());
    assert_eq!(id_shares(&global), 0);
    assert_eq!(id_shares_of_many([&global].into_iter(), [].into_iter()), 0);
}

#[test]
fn an_answer_of_many_counts_a_vault_once_and_the_rows_without_one_as_one() {
    let (one, two) = (rows(1, &[101, 2]), rows(2, &hundred_and(1, &[101])));
    let pages = [page(&one, true), page(&two, true)];
    let stranger = node(EntityType::InternalNonFungibleVault, 9);
    // The first is listed, the second is of the resource past the page, the third of no page.
    let asked = [one[0].vault, two[100].vault, stranger, stranger];
    let shares = id_shares_of_many(pages.iter(), asked.into_iter());
    assert_eq!(shares, 102 + 200 + 1 + 1);
}
