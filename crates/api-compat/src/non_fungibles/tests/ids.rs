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
            &store.view(),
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
        &store.view(),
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
            &store.view(),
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

/// Ids that left the vault, more than one read of the store, above the held ones: the walk
/// goes on past them, from the start and from a cursor, and finds the held ones.
#[test]
fn the_walk_goes_on_past_more_left_ids_than_one_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let vault = node(EntityType::InternalNonFungibleVault, 3);
    // Places 255 and 256 cross a byte of the key, which steps back with a borrow.
    let mut ids: Vec<_> = (0..600u32)
        .map(|n| {
            (
                1000,
                n,
                false,
                NonFungibleLocalId::integer(u64::from(n) + 100),
            )
        })
        .collect();
    ids.extend((1..=3u64).map(|n| (n, 0, true, NonFungibleLocalId::integer(n))));
    put_ids(&store, &vault, &ids);
    let (held, next) = held_ids(&store.view(), &vault, None, (2, 50_000)).unwrap();
    assert_eq!(held, ["#3#", "#2#"]);
    let from = id_cursor_key(&vault, &next.unwrap()).unwrap();
    assert_eq!(
        held_ids(&store.view(), &vault, Some(from), (2, 50_000)).unwrap(),
        (vec!["#1#".to_owned()], None)
    );
    // From a cursor among the left ids: the same held ones.
    let among = nf_order_key(vault.as_bytes(), 1000, 400);
    let (held, _) = held_ids(&store.view(), &vault, Some(among), (5, 50_000)).unwrap();
    assert_eq!(held, ["#3#", "#2#", "#1#"]);
}

/// One less, as a number of the key's length; none below all zeros.
#[test]
fn a_key_steps_back_with_a_borrow_and_not_below_zero() {
    let mut key = [1u8, 0, 0];
    assert!(super::super::step_back(&mut key));
    assert_eq!(key, [0, 0xff, 0xff]);
    let mut zero = [0u8, 0];
    assert!(!super::super::step_back(&mut zero));
}
