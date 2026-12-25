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
        let (ids, next) = held_ids(&store.view(), &vault, from, (100, 50_000)).unwrap();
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
    let request = |per_vault| NonFungiblesRequest {
        address: "account",
        per_vault,
        cursor: None,
    };
    let mut global = non_fungibles_page(rows.clone(), &enc(), state(), &request(false)).unwrap();
    assert_eq!(listed_vaults(&mut global).count(), 0);
    let NonFungibleItem::Global {
        amount,
        last_updated_at_state_version,
        ..
    } = &global.items[0]
    else {
        panic!("global");
    };
    assert_eq!((*amount, *last_updated_at_state_version), (2, 8));
    let mut page = non_fungibles_page(rows, &enc(), state(), &request(true)).unwrap();
    // Until they are filled in, no ids.
    let bare = serde_json::to_value(&page).unwrap();
    let first = &bare["items"][0]["vaults"]["items"][0];
    assert_eq!(first.get("items"), None);
    fill_ids(&store.view(), listed_vaults(&mut page), 50_000).unwrap();
    let per_vault = serde_json::to_value(page).unwrap();
    let vaults = &per_vault["items"][0]["vaults"]["items"];
    // Newest vault first; ids newest first; an empty vault is listed with no ids.
    assert_eq!(vaults[0]["total_count"], 0);
    assert_eq!(vaults[0]["items"], serde_json::json!([]));
    assert_eq!(vaults[1]["total_count"], 2);
    assert_eq!(vaults[1]["items"], serde_json::json!(["#6#", "#1#"]));
}

/// A read stops at its limit, held ids or not, and its cursor goes on just below; at the limit
/// the cursor is there even with nothing below, as the Gateway's.
#[test]
fn held_ids_stop_at_the_read_limit_and_go_on_from_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let vault = node(EntityType::InternalNonFungibleVault, 1);
    // Newest first: 300 left ids, #2 held, #1 left, #0 held; past one piece of the walk.
    let entries: Vec<_> = (0..303u32)
        .map(|n| {
            let held = n == 0 || n == 2;
            (9, n, held, NonFungibleLocalId::integer(u64::from(n)))
        })
        .collect();
    put_ids(&store, &vault, &entries);
    let read = |from: &Option<String>, limit| {
        let from = from.as_ref().map(|c| id_cursor_key(&vault, c).unwrap());
        held_ids(&store.view(), &vault, from, (100, limit)).unwrap()
    };
    assert_eq!(read(&None, 304), (vec!["#2#".into(), "#0#".into()], None));
    for limit in [299, 300] {
        let (ids, next) = read(&None, limit);
        assert_eq!(ids, [""; 0], "{limit}");
        assert_eq!(read(&next, 50_000).0, ["#2#", "#0#"], "{limit}");
    }
    let (ids, next) = read(&None, 301);
    assert_eq!(ids, ["#2#"]);
    assert_eq!(read(&next, 50_000), (vec!["#0#".into()], None));
    let (ids, next) = read(&None, 303);
    assert_eq!(ids, ["#2#", "#0#"]);
    assert_eq!(read(&next, 50_000), (vec![], None));
    assert!(next.is_some());
}

#[test]
fn the_vaults_of_an_answer_share_the_entries_read_and_each_has_one() {
    let shares = [0, 1, 2, 3, 50_000, 200_000].map(read_share);
    assert_eq!(shares, [50_000, 50_000, 25_000, 16_666, 1, 1]);
}
