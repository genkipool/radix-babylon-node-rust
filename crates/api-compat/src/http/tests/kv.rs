use super::*;

/// An index holding a key-value store of `u8`s: key 1 holding 10 since 21, key 2 holding 20
/// (locked) since 22; with the store's address, an unknown store's and a fungible's.
fn kv_index(dir: &std::path::Path) -> (Store, String, String, String) {
    kv_index_with(dir, |_, _| {})
}

/// [`kv_index`] with `more` rows in its batch (given the store's node).
fn kv_index_with(
    dir: &std::path::Path,
    more: impl FnOnce(&mut Batch, &NodeId),
) -> (Store, String, String, String) {
    use radix_common::address::AddressBech32Encoder;
    use radix_common::prelude::*;
    use radixd_index_store::{first_seen_order_key, kv_entry_value};
    let (store, _) = index(dir);
    let kv = node(EntityType::InternalKeyValueStore, 5);
    let (type_id, schema) = generate_full_schema_from_single_type::<u8, ScryptoCustomSchema>();
    let hash = SchemaHash(Hash([7; 32]));
    let sub = GenericSubstitution::Local(ScopedTypeId(hash, type_id));
    let mut rows = Batch::new(51, 51);
    rows.put(
        Table::KvType,
        kv.as_bytes().to_vec(),
        scrypto_encode(&(sub.clone(), sub)).unwrap(),
    );
    rows.put(
        Table::Schema,
        [kv.as_bytes(), &hash.0.0[..]].concat(),
        scrypto_encode(&schema).unwrap(),
    );
    for n in [1u8, 2] {
        let k = scrypto_encode(&n).unwrap();
        rows.put(
            Table::KvKeyOrder,
            first_seen_order_key(kv.as_bytes(), 20 + u64::from(n), 0, &k),
            Vec::new(),
        );
        rows.put(
            Table::KvEntry,
            [
                kv.as_bytes(),
                &k[..],
                &(20 + u64::from(n)).to_be_bytes()[..],
            ]
            .concat(),
            kv_entry_value(Some(&scrypto_encode(&(n * 10)).unwrap()), n == 2),
        );
    }
    rows.put(
        Table::KvCount,
        [kv.as_bytes(), &22u64.to_be_bytes()[..]].concat(),
        2u64.to_be_bytes().to_vec(),
    );
    more(&mut rows, &kv);
    store.commit(&rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let store_address = address(&kv);
    let unknown = address(&node(EntityType::InternalKeyValueStore, 9));
    let fungible = address(&node(EntityType::GlobalFungibleResourceManager, 2));
    (store, store_address, unknown, fungible)
}

#[test]
fn key_value_store_routes_answer_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, store_address, _, _) = kv_index(dir.path());
    with_server(store, move |base| {
        let keys = "/state/key-value-store/keys";
        let data = "/state/key-value-store/data";
        let (status, body) = post_to(
            base,
            keys,
            &json!({"key_value_store_address": store_address}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["key_value_store_address"], store_address.as_str());
        assert!(body.get("next_cursor").is_none());
        assert_eq!(body["items"][0]["key"]["raw_hex"], "5c0702");
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 22);
        assert_eq!(body["items"][1]["key"]["programmatic_json"]["value"], "1");
        let (status, body) = post_to(
            base,
            keys,
            &json!({"key_value_store_address": store_address, "limit_per_page": 1}),
        );
        assert_eq!(status, 200, "{body}");
        let cursor = body["next_cursor"].as_str().unwrap().to_owned();
        let (status, body) = post_to(
            base,
            keys,
            &json!({"key_value_store_address": store_address, "cursor": cursor,
                    "at_ledger_state": {"state_version": 51}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["key"]["raw_hex"], "5c0701");
        let (status, body) = post_to(
            base,
            data,
            &json!({"key_value_store_address": store_address,
                    "keys": [{"key_hex": "5c0702"}, {"key_hex": "5C0701"}, {"key_hex": "5c0709"},
                             {"key_hex": "5c0702"}]}),
        );
        assert_eq!(status, 200, "{body}");
        let entries = body["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["is_locked"], true);
        assert_eq!(entries[0]["value"]["programmatic_json"]["value"], "20");
        assert_eq!(entries[1]["key"]["raw_hex"], "5c0701");
        assert_eq!(entries[1]["is_locked"], false);
    });
}

#[test]
fn key_value_store_routes_refuse_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, store_address, unknown, fungible) = kv_index(dir.path());
    with_server(store, move |base| {
        let keys = "/state/key-value-store/keys";
        let data = "/state/key-value-store/data";
        // Refusals: unknown store, another kind of entity, the keys' checks.
        for (route, request, code, path, message) in [
            (
                keys,
                json!({"key_value_store_address": unknown}),
                404,
                None,
                "Entity not found",
            ),
            (
                keys,
                json!({"key_value_store_address": fungible}),
                400,
                None,
                "Invalid entity",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": []}),
                400,
                Some("Keys"),
                "'Keys' must not be empty.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": [null]}),
                400,
                Some("Keys[0]"),
                "'Keys' must not be empty.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": [{}]}),
                400,
                Some("Keys[0]"),
                "Either key_hex or key_json must be not empty.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": [{"key_hex": "5c0"}]}),
                400,
                Some("Keys[0].KeyHex"),
                "'Key Hex' must be HEX-encoded value.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": [{"key_hex": "zz"}]}),
                400,
                Some("Keys[0].KeyHex"),
                "'Key Hex' must be HEX-encoded value.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address,
                          "keys": vec![json!({"key_hex": "5c0701"}); 101]}),
                400,
                Some("Keys.Count"),
                "'Keys Count' must be less than or equal to '100'.",
            ),
            (
                data,
                json!({"key_value_store_address": unknown, "keys": [{"key_hex": "5c0701"}]}),
                404,
                None,
                "Entity not found",
            ),
        ] {
            let (status, body) = post_to(base, route, &request);
            assert_eq!(status, code, "{request} {body}");
            match path {
                None => assert_eq!(body["message"], message, "{body}"),
                Some(path) => {
                    let error = &body["details"]["validation_errors"][0];
                    assert_eq!(error["path"], path, "{body}");
                    assert_eq!(error["errors"][0], message, "{body}");
                }
            }
        }
        // key_json: read as the Gateway's SDK reads it and encoded as its toolkit does; a
        // key the toolkit cannot encode is left out unreported, a shape error refused.
        let (status, body) = post_to(
            base,
            data,
            &json!({"key_value_store_address": store_address,
                    "keys": [{"key_json": {"kind": "U8", "value": "1"}},
                             {"key_json": {"Kind": "U8", "Value": 2}},
                             {"key_json": {"kind": "u8", "value": "9"}},
                             {"key_json": {"kind": "U8", "value": "x"}},
                             {"key_json": {"kind": "U16", "value": "1"}}]}),
        );
        assert_eq!(status, 200, "{body}");
        let found: Vec<_> = body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["key"]["raw_hex"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(found, ["5c0701", "5c0702"]);
        let (status, body) = post_to(
            base,
            data,
            &json!({"key_value_store_address": store_address,
                    "keys": [{"key_json": {"kind": "U8"}}]}),
        );
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["details"]["validation_errors"][0]["path"], "value");
    });
}

/// A stored key that does not decode is the index's fault: a 500, not a page that leaves it out.
#[test]
fn a_key_the_index_cannot_read_is_a_server_error() {
    use radixd_index_store::{first_seen_order_key, kv_entry_value};
    let dir = tempfile::tempdir().unwrap();
    let (store, store_address, _, _) = kv_index_with(dir.path(), |rows, kv| {
        let bad = [0xff_u8];
        rows.put(
            Table::KvKeyOrder,
            first_seen_order_key(kv.as_bytes(), 23, 0, &bad),
            Vec::new(),
        );
        rows.put(
            Table::KvEntry,
            [kv.as_bytes(), &bad[..], &23u64.to_be_bytes()[..]].concat(),
            kv_entry_value(Some(&[1]), false),
        );
    });
    with_server(store, move |base| {
        let (status, body) = post_to(
            base,
            "/state/key-value-store/keys",
            &json!({"key_value_store_address": store_address}),
        );
        assert_eq!(status, 500, "{body}");
        assert_eq!(
            body["message"], "Internal server error: the index does not read",
            "{body}"
        );
    });
}
