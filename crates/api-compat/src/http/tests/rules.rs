use super::*;

/// [`metadata_index`] with resource preferences on the account created at 21 (two resources
/// written together at 22, the first again at 23) and a non-fungible badge as its authorized
/// depositor at 22; and a resource that exists: (store, [the account, the account created at
/// 51, an unknown resource, a pre-allocated account, the resource, a pre-allocated identity]).
fn rules_index(dir: &std::path::Path) -> (Store, [String; 6]) {
    use radix_common::address::AddressBech32Encoder;
    use radix_common::prelude::*;
    use radix_engine_interface::blueprints::account::ResourcePreference;
    use radix_engine_interface::blueprints::resource::ResourceOrNonFungible;
    use radixd_index_store::{first_seen_order_key, kv_entry_value};
    let account = node(EntityType::GlobalAccount, 7);
    let resource = node(EntityType::GlobalFungibleResourceManager, 11);
    let nf = node(EntityType::GlobalNonFungibleResourceManager, 12);
    let (store, [named, late, unknown, pre_allocated]) = metadata_index_with(dir, |rows| {
        rows.put(
            Table::GlobalEntity,
            resource.as_bytes().to_vec(),
            3u64.to_be_bytes().to_vec(),
        );
        let preference = |n: u32| {
            scrypto_encode(&ResourceAddress::new_or_panic(
                node(EntityType::GlobalFungibleResourceManager, n).0,
            ))
            .unwrap()
        };
        let allowed = scrypto_encode(&ResourcePreference::Allowed).unwrap();
        let disallowed = scrypto_encode(&ResourcePreference::Disallowed).unwrap();
        for (k, version, place, value) in [
            (preference(20), 22u64, 0u32, &allowed),
            (preference(21), 22, 1, &disallowed),
            (preference(20), 23, 0, &disallowed),
        ] {
            rows.put(
                Table::ResourcePreferenceOrder,
                first_seen_order_key(account.as_bytes(), version, place, &k),
                Vec::new(),
            );
            rows.put(
                Table::ResourcePreferenceEntry,
                [account.as_bytes(), &k[..], &version.to_be_bytes()[..]].concat(),
                kv_entry_value(Some(value), false),
            );
        }
        let badge = scrypto_encode(&ResourceOrNonFungible::NonFungible(
            NonFungibleGlobalId::new(
                ResourceAddress::new_or_panic(nf.0),
                NonFungibleLocalId::string("b").unwrap(),
            ),
        ))
        .unwrap();
        rows.put(
            Table::AuthorizedDepositorOrder,
            first_seen_order_key(account.as_bytes(), 22, 2, &badge),
            Vec::new(),
        );
        rows.put(
            Table::AuthorizedDepositorEntry,
            [account.as_bytes(), &badge[..], &22u64.to_be_bytes()[..]].concat(),
            kv_entry_value(Some(&scrypto_encode(&()).unwrap()), false),
        );
    });
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    (
        store,
        [
            named,
            late,
            unknown,
            pre_allocated,
            address(&resource),
            address(&node(EntityType::GlobalPreallocatedEd25519Identity, 13)),
        ],
    )
}

#[test]
fn the_resource_preferences_route_answers_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, ..]) = rules_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/account/page/resource-preferences";
        let (status, body) = post_to(base, route, &json!({"account_address": account}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["account_address"], account.as_str());
        assert_eq!(body["ledger_state"]["state_version"], 51);
        assert!(body.get("next_cursor").is_none());
        let rules: Vec<_> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (
                    i["resource_preference_rule"].clone(),
                    i["last_updated_at_state_version"].clone(),
                )
            })
            .collect();
        assert_eq!(
            rules,
            vec![
                (json!("Disallowed"), json!(23)),
                (json!("Disallowed"), json!(22))
            ]
        );
        // A page of one, then the next by its offset cursor.
        let (status, body) = post_to(
            base,
            route,
            &json!({"account_address": account, "limit_per_page": 1}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        let cursor = body["next_cursor"].as_str().unwrap().to_owned();
        assert_eq!(cursor, "eyJvIjoxfQ==");
        let (status, body) = post_to(
            base,
            route,
            &json!({"account_address": account, "cursor": cursor, "limit_per_page": 1,
                    "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 22);
        assert!(body.get("next_cursor").is_none());
        // Past the last entry: nothing, and a count of 0 as the Gateway gives.
        let (status, body) = post_to(
            base,
            route,
            &json!({"account_address": account, "cursor": "eyJvIjo1fQ==",
                    "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            (body["total_count"].clone(), body["items"].clone()),
            (json!(0), json!([]))
        );
    });
}

#[test]
fn the_authorized_depositors_route_answers_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, late, _, pre_allocated, ..]) = rules_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/account/page/authorized-depositors";
        let (status, body) = post_to(base, route, &json!({"account_address": account}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 1);
        assert_eq!(body["items"][0]["badge_type"], "NonFungibleBadge");
        assert_eq!(body["items"][0]["non_fungible_id"], "<b>");
        // An account created later, and a pre-allocated one off the ledger: none.
        for address in [&late, &pre_allocated] {
            let (status, body) = post_to(base, route, &json!({"account_address": address}));
            assert_eq!(status, 200, "{body}");
            assert_eq!(
                (body["total_count"].clone(), body["items"].clone()),
                (json!(0), json!([]))
            );
        }
    });
}

#[test]
fn the_account_rules_routes_refuse_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, late, unknown, _, resource, identity]) = rules_index(dir.path());
    with_server(store, move |base| {
        for route in [
            "/state/account/page/resource-preferences",
            "/state/account/page/authorized-depositors",
        ] {
            for (request, code, path, message) in [
                (
                    json!({"account_address": unknown}),
                    404,
                    None,
                    "Entity not found",
                ),
                (
                    json!({"account_address": resource}),
                    400,
                    None,
                    "Invalid entity",
                ),
                (
                    json!({"account_address": identity}),
                    400,
                    None,
                    "Invalid entity",
                ),
                (
                    json!({"account_address": late, "at_ledger_state": {"state_version": 50}}),
                    404,
                    None,
                    "Entity not found",
                ),
                (json!({}), 400, Some("account_address"), ""),
                (
                    json!({"account_address": null}),
                    400,
                    Some("AccountAddress"),
                    "'Account Address' must not be empty.",
                ),
                (
                    json!({"account_address": account, "limit_per_page": 0}),
                    400,
                    Some("LimitPerPage"),
                    "'Limit Per Page' must be greater than '0'.",
                ),
                (
                    json!({"account_address": account, "cursor": "zz",
                           "at_ledger_state": {"state_version": 50}}),
                    400,
                    Some("Cursor"),
                    "'Cursor' must be Base64-encoded value.",
                ),
                (
                    json!({"account_address": account, "cursor": "eyJvIjoxfQ=="}),
                    400,
                    Some("AtLedgerState"),
                    "AtLedgerState.StateVersion is required if cursor is provided",
                ),
                (
                    json!({"account_address": "account_tdx_2_1nope"}),
                    400,
                    Some("AccountAddress"),
                    "'AccountAddress' must be a valid Bech32M-encoded RadixAddress.",
                ),
            ] {
                let (status, body) = post_to(base, route, &request);
                assert_eq!(status, code, "{route} {request} {body}");
                match path {
                    None => assert_eq!(body["message"], message, "{body}"),
                    Some(path) => {
                        let error = &body["details"]["validation_errors"][0];
                        assert_eq!(error["path"], path, "{body}");
                        if !message.is_empty() {
                            assert_eq!(error["errors"][0], message, "{body}");
                        }
                    }
                }
            }
            // Base64 that is not an offset cursor reads as the first page.
            let (status, body) = post_to(
                base,
                route,
                &json!({"account_address": account, "cursor": "AAAA",
                        "at_ledger_state": {"state_version": 50}}),
            );
            assert_eq!(status, 200, "{body}");
        }
    });
}
