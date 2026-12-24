use super::*;

#[test]
fn held_ids_page_newest_first_past_left_ones_and_the_cursor_walks_them_all_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let vault = node(EntityType::InternalNonFungibleVault, 1);
    // 700 entries over 350 versions, two per version (places 0 and 255 to cross a byte);
    // every third one has left the vault.
    let mut entries = Vec::new();
    for i in 0..700u32 {
        let first = 10 + u64::from(i / 2);
        let place = if i % 2 == 0 { 0 } else { 255 };
        entries.push((
            first,
            place,
            i % 3 != 0,
            NonFungibleLocalId::integer(u64::from(i)),
        ));
    }
    put_ids(&store, &vault, &entries);
    // Another vault's ids are not read.
    put_ids(
        &store,
        &node(EntityType::InternalNonFungibleVault, 2),
        &[(5, 0, true, NonFungibleLocalId::integer(9999))],
    );
    let mut expected: Vec<String> = entries
        .iter()
        .filter(|e| e.2)
        .map(|e| e.3.to_string())
        .collect();
    expected.reverse();

    let mut seen = Vec::new();
    let mut from = None;
    let mut pages = 0;
    loop {
        let (ids, next) = held_ids(&store.view(), &vault, from, 100).unwrap();
        pages += 1;
        assert!(ids.len() <= 100);
        seen.extend(ids);
        match next {
            Some(cursor) => from = Some(id_cursor_key(&vault, &cursor).unwrap()),
            None => break,
        }
    }
    assert_eq!(seen, expected);
    assert_eq!(pages, expected.len().div_ceil(100));
}

#[test]
fn global_items_count_ids_and_vault_items_carry_them_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 1);
    let (v1, v2) = (
        node(EntityType::InternalNonFungibleVault, 1),
        node(EntityType::InternalNonFungibleVault, 2),
    );
    let id = NonFungibleLocalId::integer;
    put_ids(&store, &v1, &[(5, 0, true, id(1)), (6, 0, true, id(6))]);
    let rows = vec![
        VaultRow {
            resource,
            vault: v1,
            created: (5, 0),
            amount: Decimal::from(2),
            last_updated: 6,
        },
        VaultRow {
            resource,
            vault: v2,
            created: (7, 0),
            amount: Decimal::ZERO,
            last_updated: 8,
        },
    ];
    let request = |per_vault, include_ids| NonFungiblesRequest {
        address: "account",
        per_vault,
        include_ids,
        cursor: None,
    };
    let global = non_fungibles_page(
        &store.view(),
        rows.clone(),
        &enc(),
        state(),
        &request(false, true),
    )
    .unwrap();
    let NonFungibleItem::Global {
        amount,
        last_updated_at_state_version,
        ..
    } = &global.items[0]
    else {
        panic!("global");
    };
    assert_eq!((*amount, *last_updated_at_state_version), (2, 8));
    let per_vault = serde_json::to_value(
        non_fungibles_page(
            &store.view(),
            rows.clone(),
            &enc(),
            state(),
            &request(true, true),
        )
        .unwrap(),
    )
    .unwrap();
    let vaults = &per_vault["items"][0]["vaults"]["items"];
    // Newest vault first; ids newest first; an empty vault is listed with no ids.
    assert_eq!(vaults[0]["total_count"], 0);
    assert_eq!(vaults[0]["items"], serde_json::json!([]));
    assert_eq!(vaults[1]["total_count"], 2);
    assert_eq!(vaults[1]["items"], serde_json::json!(["#6#", "#1#"]));
    // Without the opt-in, no ids.
    let bare = serde_json::to_value(
        non_fungibles_page(&store.view(), rows, &enc(), state(), &request(true, false)).unwrap(),
    )
    .unwrap();
    assert!(
        bare["items"][0]["vaults"]["items"][0]
            .get("items")
            .is_none()
    );
}
