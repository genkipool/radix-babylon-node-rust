use super::*;

/// A vault's ids walked a page of 2 at a time come out once each, newest first, and a
/// vault the entity does not hold reads empty.
#[test]
fn the_ids_page_walks_with_its_cursor_and_knows_only_the_entitys_vaults() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let (owner, resource) = (
        node(EntityType::GlobalAccount, 1),
        node(EntityType::GlobalNonFungibleResourceManager, 2),
    );
    let vault = node(EntityType::InternalNonFungibleVault, 3);
    let ids: Vec<_> = (1..=5u64)
        .map(|n| (n * 10, 0, n != 3, NonFungibleLocalId::integer(n)))
        .collect();
    put_ids(&store, &vault, &ids);
    let rows = vec![VaultRow {
        resource,
        vault,
        created: (1, 0),
        amount: Decimal::from(4),
        last_updated: 50,
    }];
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = ids_page(
            &store,
            &rows,
            &enc(),
            state(),
            (&owner, &resource, &vault),
            (cursor.as_deref(), 2),
        )
        .unwrap();
        assert_eq!(page.total_count, 4);
        assert!(page.items.len() <= 2);
        seen.extend(page.items);
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, ["#5#", "#4#", "#2#", "#1#"]);
    let other = node(EntityType::InternalNonFungibleVault, 4);
    let page = ids_page(
        &store,
        &rows,
        &enc(),
        state(),
        (&owner, &resource, &other),
        (None, 100),
    )
    .unwrap();
    assert_eq!((page.total_count, page.items.len()), (0, 0));
    // A cursor that is not one of this route's: the first page.
    let ids = |cursor| {
        ids_page(
            &store,
            &rows,
            &enc(),
            state(),
            (&owner, &resource, &vault),
            (cursor, 2),
        )
        .map(|page| page.items)
    };
    assert_eq!(ids(Some("zz")).unwrap(), ids(None).unwrap());
}
