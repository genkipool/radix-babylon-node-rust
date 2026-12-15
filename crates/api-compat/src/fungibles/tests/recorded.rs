use super::*;

#[test]
fn the_vaults_route_walks_a_resource_s_vaults_from_the_fungibles_page_s_vault_cursor() {
    let n = 2 * PAGE_SIZE as u32 + 7;
    let mut rows: Vec<_> = (0..n)
        .map(|i| row(1, i, (u64::from(i / 2), i % 2), "1", 1))
        .collect();
    // Another resource's vault is not listed.
    rows.push(row(2, 9999, (1, 0), "5", 1));
    let first = page(rows.clone(), true, None);
    let FungibleItem::Vault { vaults, .. } = first
        .items
        .iter()
        .find(|i| matches!(i, FungibleItem::Vault { resource_address, .. } if *resource_address == addr(1)))
        .unwrap()
    else {
        panic!("per vault");
    };
    let mut seen: Vec<String> = vaults
        .items
        .iter()
        .map(|v| v.vault_address.clone())
        .collect();
    let mut cursor = vaults.next_cursor.clone();
    while let Some(c) = cursor {
        let p = vaults_page_from_rows(
            rows.clone(),
            &enc(),
            state(),
            (
                &owner(),
                &node(EntityType::GlobalFungibleResourceManager, 1),
            ),
            Some(&c),
        )
        .unwrap();
        assert_eq!(p.total_count, u64::from(n));
        assert_eq!(p.resource_address, addr(1));
        seen.extend(p.items.iter().map(|v| v.vault_address.clone()));
        cursor = p.next_cursor;
    }
    assert_eq!(seen.len(), n as usize);
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), n as usize);
}

/// The recorded fungible-vaults answers that fit a page, rebuilt from their own vaults.
#[test]
fn recorded_vault_pages_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let mut checked = 0;
    for entry in walk(std::path::Path::new(&root)) {
        let name = entry.to_string_lossy().into_owned();
        if !name.ends_with("state__entity__page__fungible-vaults.jsonl.gz") {
            continue;
        }
        let network = if name.contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        let dec = AddressBech32Decoder::new(&network);
        let node_of = |a: &serde_json::Value| -> NodeId {
            let (_, bytes) = dec.validate_and_decode(a.as_str().unwrap()).unwrap();
            NodeId(bytes.try_into().unwrap())
        };
        for line in gunzip_lines(&entry) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            let response = &record["response"];
            if response.get("ledger_state").is_none()
                || response.get("next_cursor").is_some()
                || record["request"].get("cursor").is_some()
            {
                continue;
            }
            let owner = node_of(&response["address"]);
            let resource = node_of(&response["resource_address"]);
            let mut key = u64::MAX / 2;
            let rows = response["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    key -= 1;
                    VaultRow {
                        resource,
                        vault: node_of(&v["vault_address"]),
                        created: (key, 0),
                        amount: Decimal::try_from(v["amount"].as_str().unwrap()).unwrap(),
                        last_updated: v["last_updated_at_state_version"].as_u64().unwrap(),
                    }
                })
                .collect();
            let ls = &response["ledger_state"];
            let ours = vaults_page_from_rows(
                rows,
                &AddressBech32Encoder::new(&network),
                LedgerState {
                    network: ls["network"].as_str().unwrap().into(),
                    state_version: ls["state_version"].as_u64().unwrap(),
                    proposer_round_timestamp: ls["proposer_round_timestamp"]
                        .as_str()
                        .unwrap()
                        .into(),
                    epoch: ls["epoch"].as_u64().unwrap(),
                    round: ls["round"].as_u64().unwrap(),
                },
                (&owner, &resource),
                None,
            )
            .unwrap();
            assert_eq!(&serde_json::to_value(&ours).unwrap(), response);
            checked += 1;
        }
    }
    assert!(checked > 0, "no recorded vault page checked");
    println!("recorded fungible-vaults answers equal: {checked}");
}
