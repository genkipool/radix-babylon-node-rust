use super::*;

#[test]
fn resources_come_newest_first_and_ties_go_by_place_in_the_receipt() {
    let p = page(
        vec![
            row(1, 10, (5, 0), "1", 5),
            row(2, 20, (9, 0), "2", 9),
            // Created in the same transaction as resource 2's vault, but after it.
            row(3, 30, (9, 1), "3", 9),
        ],
        false,
        None,
    );
    assert_eq!(resource_order(&p), vec![addr(3), addr(2), addr(1)]);
    assert_eq!(p.total_count, 3);
    assert_eq!(p.next_cursor, None);
}

#[test]
fn a_resource_is_first_seen_with_its_first_vault_and_its_vaults_go_newest_first() {
    let p = page(
        vec![
            row(1, 10, (2, 0), "1", 40),
            row(1, 11, (8, 0), "0", 8),
            row(2, 20, (5, 0), "7", 5),
        ],
        true,
        None,
    );
    // Resource 1 was first seen at 2, before resource 2 (5), so it comes last.
    assert_eq!(resource_order(&p), vec![addr(2), addr(1)]);
    let FungibleItem::Vault { vaults, .. } = &p.items[1] else {
        panic!("per vault");
    };
    let amounts: Vec<_> = vaults.items.iter().map(|v| v.amount.as_str()).collect();
    // The empty vault is listed, and it is the newer one.
    assert_eq!(amounts, vec!["0", "1"]);
    assert_eq!(vaults.total_count, 2);
}

#[test]
fn global_items_sum_the_vaults_and_take_the_newest_update() {
    let p = page(
        vec![
            row(1, 10, (2, 0), "1.5", 40),
            row(1, 11, (8, 0), "2.25", 30),
        ],
        false,
        None,
    );
    assert_eq!(
        p.items,
        vec![FungibleItem::Global {
            resource_address: addr(1),
            amount: "3.75".into(),
            last_updated_at_state_version: 40,
        }]
    );
}

#[test]
fn pages_hold_one_hundred_resources_and_the_cursor_walks_them_all_once() {
    let n = 2 * PAGE_SIZE as u32 + 50;
    let rows: Vec<_> = (0..n)
        .map(|i| row(i, 1000 + i, (u64::from(i / 3), i % 3), "1", 1))
        .collect();
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let p = page(rows.clone(), false, cursor.as_deref());
        assert_eq!(p.total_count, u64::from(n));
        assert!(p.items.len() <= PAGE_SIZE);
        seen.extend(resource_order(&p));
        match p.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let all = resource_order(&page(rows.clone(), false, None));
    assert_eq!(all.len(), PAGE_SIZE);
    assert_eq!(seen.len(), n as usize);
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), n as usize);
    // Newest first across pages: the first resource of all is the newest one.
    assert_eq!(seen[0], addr(n - 1));
}

#[test]
fn a_resource_with_more_than_a_page_of_vaults_gives_a_vault_cursor() {
    let rows: Vec<_> = (0..PAGE_SIZE as u32 + 1)
        .map(|i| row(1, i, (u64::from(i), 0), "1", 1))
        .collect();
    let p = page(rows, true, None);
    let FungibleItem::Vault { vaults, .. } = &p.items[0] else {
        panic!("per vault");
    };
    assert_eq!(vaults.items.len(), PAGE_SIZE);
    assert_eq!(vaults.total_count, PAGE_SIZE as u64 + 1);
    assert!(vaults.next_cursor.is_some());
}

#[test]
fn a_cursor_this_route_did_not_give_starts_at_the_first_page() {
    let page = |cursor| {
        page_from_rows(
            vec![row(1, 1, (1, 0), "1", 1)],
            &enc(),
            state(),
            &FungiblesRequest {
                owner: owner(),
                address: "a",
                per_vault: false,
                cursor,
            },
        )
    };
    for bad in ["", "zz", "00", &"00".repeat(41)] {
        assert_eq!(page(Some(bad)), page(None), "{bad}");
    }
}

/// The recorded answers (outside the repository, `RADIXD_RECORDINGS` = the `gateway-recordings`
/// folder): each one whole on a page is rebuilt from its own vaults, and the JSON must be the
/// Gateway's, byte for byte once parsed (field names, nesting, amounts' text, left-out fields).
#[test]
fn recorded_answers_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let mut checked = 0;
    for entry in walk(std::path::Path::new(&root)) {
        if !entry.ends_with("stokenet/state__entity__page__fungibles.jsonl.gz")
            && !entry.ends_with("mainnet/state__entity__page__fungibles.jsonl.gz")
        {
            continue;
        }
        let network = if entry.to_string_lossy().contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        for line in gunzip_lines(&entry) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            if rebuild_and_compare(&network, &record) {
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no recorded answer checked");
    println!("recorded fungibles answers equal: {checked}");
}
