use super::*;

#[test]
fn the_metadata_route_answers_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, ..]) = metadata_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/page/metadata";
        let (status, body) = post_to(base, route, &json!({"address": account}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["address"], account.as_str());
        assert!(body.get("next_cursor").is_none());
        assert_eq!(body["items"][0]["key"], "description");
        assert_eq!(body["items"][0]["is_locked"], true);
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 22);
        assert_eq!(
            body["items"][0]["value"]["typed"],
            json!({"type": "String", "value": "D"})
        );
        assert_eq!(body["items"][1]["key"], "name");
        // A page of one, then the rest by its cursor at a fixed version.
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": account, "limit_per_page": 1}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        let cursor = body["next_cursor"].as_str().unwrap().to_owned();
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": account, "cursor": cursor,
                    "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["key"], "name");
        assert_eq!(body["ledger_state"]["state_version"], 50);
    });
}

#[test]
fn the_metadata_route_finds_entities_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [_, late, _, pre_allocated]) = metadata_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/page/metadata";
        // An entity created at 51 exists then, not at 50.
        let (status, body) = post_to(base, route, &json!({"address": late}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            (body["total_count"].clone(), body["items"].clone()),
            (json!(0), json!([]))
        );
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": late, "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 404, "{body}");
        // A pre-allocated account off the ledger: its owner keys and badge.
        let (status, body) = post_to(base, route, &json!({"address": pre_allocated}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["items"][0]["key"], "owner_keys");
        assert_eq!(body["items"][1]["key"], "owner_badge");
        assert_eq!(body["items"][1]["last_updated_at_state_version"], 0);
    });
}

#[test]
fn the_metadata_route_refuses_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, _, unknown, _]) = metadata_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/page/metadata";
        for (request, code, path, message) in [
            (json!({"address": unknown}), 404, None, "Entity not found"),
            (json!({}), 400, None, ""),
            (
                json!({"address": account, "limit_per_page": 0}),
                400,
                Some("LimitPerPage"),
                "'Limit Per Page' must be greater than '0'.",
            ),
            (
                json!({"address": account, "cursor": "zz",
                       "at_ledger_state": {"state_version": 50}}),
                400,
                Some("Cursor"),
                "'Cursor' must be Base64-encoded value.",
            ),
            (
                json!({"address": account, "cursor": "AAAA"}),
                400,
                Some("AtLedgerState"),
                "AtLedgerState.StateVersion is required if cursor is provided",
            ),
            (
                json!({"address": "account_tdx_2_1nope"}),
                400,
                Some("Address"),
                "",
            ),
            (
                json!({"address": account, "at_ledger_state": {"state_version": 99}}),
                400,
                Some("?"),
                "State version is beyond the end of the known ledger",
            ),
        ] {
            let (status, body) = post_to(base, route, &request);
            assert_eq!(status, code, "{request} {body}");
            match path {
                None if !message.is_empty() => assert_eq!(body["message"], message, "{body}"),
                None => {}
                Some(path) => {
                    let error = &body["details"]["validation_errors"][0];
                    assert_eq!(error["path"], path, "{body}");
                    if !message.is_empty() {
                        assert_eq!(error["errors"][0], message, "{body}");
                    }
                }
            }
        }
        // The limit is capped at 100, as the Gateway's page size.
        let (status, _) = post_to(
            base,
            route,
            &json!({"address": account, "limit_per_page": 100_000}),
        );
        assert_eq!(status, 200);
    });
}

/// A stored metadata value that does not decode is the index's fault: a 500.
#[test]
fn a_metadata_value_the_index_cannot_read_is_a_server_error() {
    use radix_common::prelude::scrypto_encode;
    use radixd_index_store::{first_seen_order_key, kv_entry_value};
    let account = node(EntityType::GlobalAccount, 7);
    let dir = tempfile::tempdir().unwrap();
    let (store, [address, ..]) = metadata_index_with(dir.path(), |rows| {
        let key = scrypto_encode(&"bad".to_string()).unwrap();
        rows.put(
            Table::MetadataKeyOrder,
            first_seen_order_key(account.as_bytes(), 23, 0, &key),
            Vec::new(),
        );
        rows.put(
            Table::MetadataEntry,
            [account.as_bytes(), &key[..], &23u64.to_be_bytes()[..]].concat(),
            kv_entry_value(Some(&[0xff]), false),
        );
    });
    with_server(store, move |base| {
        let (status, body) = post_to(
            base,
            "/state/entity/page/metadata",
            &json!({"address": address}),
        );
        assert_eq!(status, 500, "{body}");
        assert_eq!(
            body["message"], "Internal server error: the index does not read",
            "{body}"
        );
    });
}
