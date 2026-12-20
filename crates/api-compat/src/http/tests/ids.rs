use super::*;

/// The index of [`index`] at 51, where the badge minted #1 at 20, #6 and #3 at 48 (in that
/// order) and #9 at 51.
fn mints_index(dir: &std::path::Path) -> Store {
    use radix_common::data::scrypto::model::NonFungibleLocalId;
    use radix_common::data::scrypto::scrypto_encode;
    use radixd_index_store::first_seen_order_key;
    let (store, _) = index(dir);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let mut rows = Batch::new(51, 51);
    for (count, (version, place, n)) in
        (1u64..).zip([(20, 0, 1), (48, 0, 6), (48, 1, 3), (51, 0, 9)])
    {
        rows.put(
            Table::NfMintOrder,
            first_seen_order_key(
                nft.as_bytes(),
                version,
                place,
                &scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap(),
            ),
            u64::to_be_bytes(count).to_vec(),
        );
    }
    store.commit(&rows).unwrap();
    store
}

#[test]
fn a_resource_s_ids_are_paged_in_mint_order_at_any_version_with_a_ledger_state() {
    use radix_common::address::AddressBech32Encoder;
    let dir = tempfile::tempdir().unwrap();
    let store = mints_index(dir.path());
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let resource = address(&node(EntityType::GlobalNonFungibleResourceManager, 5));
    let route = "/state/non-fungible/ids";
    with_server(store, move |base| {
        let ask = |extra: Value| {
            let mut body = json!({"resource_address": resource});
            for (k, v) in extra.as_object().unwrap() {
                body[k] = v.clone();
            }
            post_to(base, route, &body)
        };
        let (status, body) = ask(json!({}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 51);
        assert_eq!(body["resource_address"], resource.as_str());
        assert_eq!(
            body["non_fungible_ids"],
            json!({"total_count": 4, "items": ["#1#", "#6#", "#3#", "#9#"]})
        );
        // Two pages of two, the second at the first's version.
        let (_, first) = ask(json!({"limit_per_page": 2}));
        assert_eq!(first["non_fungible_ids"]["items"], json!(["#1#", "#6#"]));
        let cursor = first["non_fungible_ids"]["next_cursor"].clone();
        assert!(cursor.is_string(), "{first}");
        let (status, second) = ask(
            json!({"limit_per_page": 2, "cursor": cursor, "at_ledger_state": {"state_version": 51}}),
        );
        assert_eq!(status, 200, "{second}");
        assert_eq!(
            second["non_fungible_ids"],
            json!({"total_count": 4, "items": ["#3#", "#9#"]})
        );
        // Earlier versions are read as they were, where the index has their ledger state.
        let (status, body) = ask(json!({"at_ledger_state": {"state_version": 48}}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 48);
        assert_eq!(
            body["non_fungible_ids"],
            json!({"total_count": 3, "items": ["#1#", "#6#", "#3#"]})
        );
        let (_, body) = ask(json!({"at_ledger_state": {"state_version": 47}}));
        assert_eq!(
            body["non_fungible_ids"],
            json!({"total_count": 1, "items": ["#1#"]})
        );
        // Before the index's first round, and past its top: not readable.
        for v in [30, 60] {
            let (status, body) = ask(json!({"at_ledger_state": {"state_version": v}}));
            assert_eq!(status, 400, "{v}: {body}");
        }
    });
}

#[test]
fn the_ids_route_refuses_as_the_gateway_refuses() {
    use radix_common::address::AddressBech32Encoder;
    let dir = tempfile::tempdir().unwrap();
    let store = mints_index(dir.path());
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let resource = address(&node(EntityType::GlobalNonFungibleResourceManager, 5));
    let fungible = address(&node(EntityType::GlobalFungibleResourceManager, 2));
    let route = "/state/non-fungible/ids";
    with_server(store, move |base| {
        let ask = |extra: Value| {
            let mut body = json!({"resource_address": resource});
            for (k, v) in extra.as_object().unwrap() {
                body[k] = v.clone();
            }
            post_to(base, route, &body)
        };
        let (_, first) = ask(json!({"limit_per_page": 2}));
        let cursor = first["non_fungible_ids"]["next_cursor"].clone();
        // The Gateway's checks: a cursor needs a version, a bad cursor, a bad limit, a
        // fungible resource, no resource.
        let (status, body) = ask(json!({"cursor": cursor}));
        assert_eq!((status, refusal(&body).0), (400, "AtLedgerState".into()));
        let (status, _) = ask(json!({"cursor": "zz", "at_ledger_state": {"state_version": 51}}));
        assert_eq!(status, 400);
        let (status, body) = ask(json!({"limit_per_page": 0}));
        assert_eq!((status, refusal(&body).0), (400, "LimitPerPage".into()));
        let (status, body) = post_to(base, route, &json!({"resource_address": fungible}));
        assert_eq!(status, 400);
        assert_eq!(body["details"]["type"], "InvalidEntityError");
        let (status, _) = post_to(base, route, &json!({}));
        assert_eq!(status, 400);
    });
}

#[test]
fn data_answers_with_the_id_type_and_refuses_as_the_gateway_refuses() {
    use radix_common::address::AddressBech32Encoder;
    use radix_common::prelude::*;
    use radixd_index_store::{PLACE_UNKNOWN, first_seen_value, map_entry_key, nf_data_value};
    #[derive(ScryptoSbor)]
    struct Badge {
        level: u8,
    }
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = index(dir.path());
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let (type_id, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    let hash = SchemaHash(Hash([7; 32]));
    let mut rows = Batch::new(51, 51);
    rows.put(
        Table::NfIdType,
        nft.as_bytes().to_vec(),
        scrypto_encode(&NonFungibleIdType::Integer).unwrap(),
    );
    rows.put(
        Table::NfDataType,
        nft.as_bytes().to_vec(),
        scrypto_encode(&GenericSubstitution::Local(ScopedTypeId(hash, type_id))).unwrap(),
    );
    rows.put(
        Table::Schema,
        [nft.as_bytes(), &hash.0.0[..]].concat(),
        scrypto_encode(&schema).unwrap(),
    );
    for (n, version, place) in [(1, 20, 0), (7, 48, PLACE_UNKNOWN)] {
        let id = scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap();
        rows.put(
            Table::NfMint,
            [nft.as_bytes(), &id[..]].concat(),
            first_seen_value(version, place),
        );
        rows.put(
            Table::NfData,
            map_entry_key(nft.as_bytes(), &id, version),
            nf_data_value(Some(&scrypto_encode(&Badge { level: 3 }).unwrap())),
        );
    }
    store.commit(&rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let resource = address(&nft);
    let fungible = address(&node(EntityType::GlobalFungibleResourceManager, 2));
    let unknown = address(&node(EntityType::GlobalNonFungibleResourceManager, 9));
    let route = "/state/non-fungible/data";
    with_server(store, move |base| {
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": ["#1#", "#7#"]}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["non_fungible_id_type"], "Integer");
        assert_eq!(body["resource_address"], resource.as_str());
        let items = body["non_fungible_ids"].as_array().unwrap();
        assert_eq!(items[0]["non_fungible_id"], "#7#");
        assert_eq!(items[1]["non_fungible_id"], "#1#");
        assert_eq!(items[1]["is_burned"], false);
        assert_eq!(items[1]["last_updated_at_state_version"], 20);
        assert_eq!(items[1]["data"]["programmatic_json"]["type_name"], "Badge");
        // #7's mint is unverified: at 47 its state is not known.
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": ["#7#"],
                    "at_ledger_state": {"state_version": 47}}),
        );
        assert_eq!(status, 400, "{body}");
        assert_eq!(
            body["details"]["validation_errors"][0]["path"],
            "AtLedgerState"
        );
        // #1 alone is known at 47.
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": ["#1#"],
                    "at_ledger_state": {"state_version": 47}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 47);
        // A fungible resource; a resource the index does not hold; no ids.
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": fungible, "non_fungible_ids": ["#1#"]}),
        );
        assert_eq!(
            (status, &body["details"]["type"]),
            (400, &json!("InvalidEntityError"))
        );
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": unknown, "non_fungible_ids": ["#1#"]}),
        );
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["message"], "Entity not found");
        assert_eq!(
            body["details"],
            json!({"type": "EntityNotFoundError", "address": unknown})
        );
        let (status, _) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": []}),
        );
        assert_eq!(status, 400);
    });
}

/// `limit_per_page` on the ids page: the Gateway's page (100) when absent or null, else what
/// is asked up to it.
#[test]
fn an_ids_page_holds_a_hundred_by_default_and_at_most_a_hundred() {
    use serde_json::json;
    for (asked, holds) in [
        (json!({}), 100),
        (json!({"limit_per_page": null}), 100),
        (json!({"limit_per_page": 7}), 7),
        (json!({"limit_per_page": 101}), 100),
    ] {
        assert_eq!(
            crate::http::entity_routes::parse_limit(&asked),
            holds,
            "{asked}"
        );
    }
}
