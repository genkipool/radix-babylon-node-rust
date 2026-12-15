use super::*;

#[test]
fn the_non_fungibles_route_answers_both_levels_and_refuses_metadata_it_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/page/non-fungibles";
        let (status, body) = post_to(base, route, &json!({"address": address}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 1);
        assert_eq!(body["items"][0]["aggregation_level"], "Global");
        assert_eq!(body["items"][0]["amount"], 2);
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 30);
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": address, "aggregation_level": "Vault",
                    "opt_ins": {"non_fungible_include_nfids": true}}),
        );
        assert_eq!(status, 200, "{body}");
        let vault = &body["items"][0]["vaults"]["items"][0];
        assert_eq!(vault["total_count"], 2);
        assert_eq!(vault["items"], json!(["#6#", "#1#"]));
        // The fungibles page does not list the non-fungible vault.
        let (_, fungibles) = post(base, &json!({"address": address}));
        assert_eq!(fungibles["total_count"], 1);
    });
}

#[test]
fn an_earlier_version_reads_non_fungible_counts_from_history_but_not_ids() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    // The account's non-fungible vault went from 2 ids (since 30) to 5 at 51.
    let account = node(EntityType::GlobalAccount, 1);
    let nf_vault = node(EntityType::InternalNonFungibleVault, 6);
    let count = |n: u64| radix_common::math::Decimal::from(n).attos().to_le_bytes();
    let mut rows = Batch::new(51, 51);
    rows.put(
        Table::EntityTx,
        [account.as_bytes(), &51u64.to_be_bytes()[..]].concat(),
        Vec::new(),
    );
    rows.put(
        Table::VaultBalance,
        nf_vault.as_bytes().to_vec(),
        vault_balance_value(count(5), 51),
    );
    for (version, n) in [(30u64, 2u64), (51, 5)] {
        rows.put(
            Table::VaultHistory,
            vault_history_key(nf_vault.as_bytes(), version),
            count(n).to_vec(),
        );
    }
    store.commit(&rows).unwrap();
    let at = move |version: u64, extra: Value| {
        let mut body = json!({"address": address, "at_ledger_state": {"state_version": version}});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        body
    };
    with_server(store, move |base| {
        let route = "/state/entity/page/non-fungibles";
        let (status, body) = post_to(base, route, &at(50, json!({})));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 50);
        assert_eq!(body["items"][0]["amount"], 2);
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 30);
        // An empty cursor is no cursor: the same first page (the mainnet Gateway reads it,
        // `request-answers.jsonl`).
        assert_eq!(
            post_to(base, route, &at(50, json!({"cursor": ""}))),
            (status, body)
        );
        let (status, body) = post_to(base, route, &at(51, json!({})));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["amount"], 5);
        // Per vault, the count without the ids; with them, refused.
        let (status, body) = post_to(base, route, &at(50, json!({"aggregation_level": "Vault"})));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["vaults"]["items"][0]["total_count"], 2);
        let ids = json!({"aggregation_level": "Vault",
                         "opt_ins": {"non_fungible_include_nfids": true}});
        let (status, body) = post_to(base, route, &at(50, ids.clone()));
        assert_eq!(status, 400, "{body}");
        assert_eq!(
            body["details"]["validation_errors"][0]["path"],
            "AtLedgerState"
        );
        // At Global the ids are not read, so the opt-in does not matter.
        let global_ids = json!({"opt_ins": {"non_fungible_include_nfids": true}});
        let (status, _) = post_to(base, route, &at(50, global_ids));
        assert_eq!(status, 200);
        let (status, _) = post_to(base, route, &at(51, ids));
        assert_eq!(status, 200);
    });
}

/// [`index`] with a `name` on its fungible resource (written at 21) and on its non-fungible
/// one (at 51).
fn named_resources_index(dir: &std::path::Path) -> (Store, String) {
    use radix_common::data::scrypto::scrypto_encode;
    use radix_engine_interface::object_modules::metadata::MetadataValue;
    use radixd_index_store::kv_entry_value;
    let (store, address) = index(dir);
    let name = scrypto_encode(&"name".to_string()).unwrap();
    let mut rows = Batch::new(51, 51);
    for (resource, text, version) in [
        (
            node(EntityType::GlobalFungibleResourceManager, 2),
            "Coin",
            21u64,
        ),
        (
            node(EntityType::GlobalNonFungibleResourceManager, 5),
            "Cards",
            51,
        ),
    ] {
        let value = scrypto_encode(&MetadataValue::String(text.into())).unwrap();
        rows.put(
            Table::MetadataEntry,
            [resource.as_bytes(), &name[..], &version.to_be_bytes()[..]].concat(),
            kv_entry_value(Some(&value), version == 51),
        );
    }
    store.commit(&rows).unwrap();
    (store, address)
}

#[test]
fn the_resource_pages_add_each_resource_s_explicit_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = named_resources_index(dir.path());
    with_server(store, move |base| {
        for (route, name, locked) in [
            ("/state/entity/page/fungibles", "Coin", false),
            ("/state/entity/page/non-fungibles", "Cards", true),
        ] {
            let (status, body) = post_to(
                base,
                route,
                &json!({"address": address,
                        "opt_ins": {"explicit_metadata": ["symbol", "name", "name"]}}),
            );
            assert_eq!(status, 200, "{route}: {body}");
            let found = &body["items"][0]["explicit_metadata"];
            assert_eq!(found["total_count"], 1, "{route}: {body}");
            assert_eq!(found["items"][0]["key"], "name");
            assert_eq!(found["items"][0]["value"]["typed"]["value"], name);
            assert_eq!(found["items"][0]["is_locked"], locked);
            // Kept with the per-vault level, next to the vaults.
            let (status, body) = post_to(
                base,
                route,
                &json!({"address": address, "aggregation_level": "Vault",
                        "opt_ins": {"explicit_metadata": ["symbol"]}}),
            );
            assert_eq!(status, 200, "{route}: {body}");
            let item = &body["items"][0];
            assert_eq!(
                item["explicit_metadata"],
                json!({"total_count": 0, "items": []})
            );
            assert_eq!(item["vaults"]["total_count"], 1);
            // None asked, or an empty list: left out, as the Gateway does.
            for opt_ins in [json!({}), json!({"explicit_metadata": []})] {
                let (status, body) = post_to(
                    base,
                    route,
                    &json!({"address": address, "opt_ins": opt_ins}),
                );
                assert_eq!(status, 200, "{route}: {body}");
                assert!(
                    body["items"][0].get("explicit_metadata").is_none(),
                    "{body}"
                );
            }
        }
    });
}

#[test]
fn the_resource_pages_refuse_explicit_metadata_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let too_many: Vec<String> = (0..21).map(|i| format!("k{i}")).collect();
        for route in [
            "/state/entity/page/fungibles",
            "/state/entity/page/non-fungibles",
        ] {
            let (status, body) = post_to(
                base,
                route,
                &json!({"address": address, "opt_ins": {"explicit_metadata": too_many}}),
            );
            assert_eq!(status, 400, "{route}");
            assert_eq!(
                body["details"]["validation_errors"][0],
                json!({"path": "OptIns.ExplicitMetadata",
                       "errors": ["Maximum 20 explicit metadata properties are allowed."]})
            );
            let (status, body) = post_to(
                base,
                route,
                &json!({"address": address,
                        "opt_ins": {"explicit_metadata": ["name", " ", "x".repeat(101)]}}),
            );
            assert_eq!(status, 400, "{route}");
            let paths: Vec<_> = body["details"]["validation_errors"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["path"].clone())
                .collect();
            assert_eq!(
                paths,
                [
                    json!("OptIns.ExplicitMetadata[1]"),
                    json!("OptIns.ExplicitMetadata[2]")
                ]
            );
        }
    });
}
