use super::*;

#[test]
fn odd_limits_and_levels_are_read_or_refused_as_the_gateway_reads_them() {
    with_account(move |base, address| {
        let with = |field: &str, v: Value| with_field(address, field, v);
        let ask = |body: &Value| post_to(base, FUNGIBLES, body);
        // limit_per_page: checked though not read on this page.
        for (v, path) in [
            (json!(0), "LimitPerPage"),
            (json!(-1), "LimitPerPage"),
            (json!(1.5), "limit_per_page"),
            (json!(1.0), "limit_per_page"),
            (json!(true), "limit_per_page"),
            (json!(2_147_483_648u64), "limit_per_page"),
        ] {
            let (status, body) = ask(&with("limit_per_page", v.clone()));
            assert_eq!((status, refusal(&body).0.as_str()), (400, path), "{v}");
        }
        // Newtonsoft reads a number in text as the number.
        for v in [
            json!(1),
            json!(1000),
            json!(2_147_483_647),
            json!("10"),
            Value::Null,
        ] {
            let (status, body) = ask(&with("limit_per_page", v.clone()));
            assert_eq!(status, 200, "{v}: {body}");
            assert_eq!(body["total_count"], 1);
        }
        // aggregation_level: names in any case and spacing, or the numbers 1 and 2; an empty
        // text is none.
        for (v, level) in [
            (json!(""), "Global"),
            (json!(" vault "), "Vault"),
            (json!("VAULT"), "Vault"),
            (json!(2), "Vault"),
            (json!("2"), "Vault"),
            (json!("gLoBaL"), "Global"),
            (json!(1), "Global"),
            (json!("1"), "Global"),
        ] {
            let (status, body) = ask(&with("aggregation_level", v.clone()));
            assert_eq!(status, 200, "{v}: {body}");
            assert_eq!(body["items"][0]["aggregation_level"], level, "{v}");
        }
        for (v, path, message) in [
            (
                json!(0),
                "AggregationLevel",
                "'Aggregation Level' has a range of values which does not include '0'.",
            ),
            (
                json!("3"),
                "AggregationLevel",
                "'Aggregation Level' has a range of values which does not include '3'.",
            ),
            (
                json!(true),
                "aggregation_level",
                "Unexpected token Boolean when parsing enum.",
            ),
            (
                json!(1.5),
                "aggregation_level",
                "Unexpected token Float when parsing enum.",
            ),
        ] {
            let (status, body) = ask(&with("aggregation_level", v.clone()));
            let (got_path, got) = refusal(&body);
            assert_eq!((status, got_path.as_str()), (400, path), "{v}");
            assert!(got[0].starts_with(message), "{v}: {got:?}");
        }
    });
}

#[test]
fn odd_cursors_and_addresses_are_read_or_refused_as_the_gateway_reads_them() {
    let mainnet = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::mainnet())
        .encode(node(EntityType::GlobalAccount, 1).as_bytes())
        .unwrap();
    with_account(move |base, address| {
        let with = |field: &str, v: Value| with_field(address, field, v);
        let ask = |body: &Value| post_to(base, FUNGIBLES, body);
        // A cursor is checked as given: an empty one wants a version too, a number is read as
        // its text (not base64).
        let (status, body) = ask(&with("cursor", json!("")));
        assert_eq!(
            (status, refusal(&body).0.as_str()),
            (400, "AtLedgerState"),
            "{body}"
        );
        let (status, body) = ask(&with("cursor", json!(5)));
        assert_eq!(status, 400);
        assert_eq!(refusal(&body).0, "Cursor");
        // Addresses: null or blank is empty, another network's says so, not text is refused.
        let refused = |v: Value| {
            let (status, body) = ask(&json!({ "address": v }));
            assert_eq!(status, 400);
            refusal(&body)
        };
        assert_eq!(
            refused(Value::Null),
            (
                "Address".into(),
                vec!["'Address' must not be empty.".into()]
            )
        );
        assert_eq!(
            refused(json!("  ")),
            (
                "Address".into(),
                vec![
                    "'Address' must not be empty.".into(),
                    "'Address' must be a valid Bech32M-encoded RadixAddress.".into()
                ]
            )
        );
        assert_eq!(
            refused(json!(mainnet)),
            (
                "Address".into(),
                vec![
                    "'Address' doesn't belong to this network. Expected network Hrp suffix: \
                     tdx_2_"
                        .into()
                ]
            )
        );
        assert_eq!(
            refused(json!("account_tdx_2_1xyz")),
            (
                "Address".into(),
                vec!["'Address' must be a valid Bech32M-encoded RadixAddress.".into()]
            )
        );
        // Newtonsoft reads a number as its text.
        assert_eq!(
            refused(json!(7)),
            (
                "Address".into(),
                vec!["'Address' must be a valid Bech32M-encoded RadixAddress.".into()]
            )
        );
        // non_fungible_include_nfids is a boolean (null is no boolean: the member is added to
        // the key, as the Gateway's input formatter adds it).
        for (v, path) in [
            (json!("yes"), "opt_ins.non_fungible_include_nfids"),
            (Value::Null, "opt_ins.non_fungible_include_nfids.opt_ins"),
        ] {
            let (status, body) = post_to(
                base,
                "/state/entity/page/non-fungibles",
                &json!({"address": address, "opt_ins": {"non_fungible_include_nfids": v}}),
            );
            assert_eq!(status, 400, "{v}");
            assert_eq!(refusal(&body).0, path);
        }
    });
}

#[test]
fn odd_bodies_are_refused_as_the_gateway_refuses_them() {
    with_account(move |base, address| {
        // Bodies: empty, not an object, a field given twice, required fields missing (each,
        // with where the body ends).
        let raw = |body: &str| {
            let (status, answer) = post_raw(base, FUNGIBLES, body);
            assert_eq!(status, 400, "{body}");
            refusal(&answer)
        };
        assert_eq!(
            raw(" "),
            (
                String::new(),
                vec!["A non-empty request body is required.".into()]
            )
        );
        assert_eq!(
            raw("null"),
            (
                String::new(),
                vec!["A non-empty request body is required.".into()]
            )
        );
        assert_eq!(
            raw("{"),
            (
                String::new(),
                vec!["Unexpected end when reading JSON. Path '', line 1, position 1.".into()]
            )
        );
        // A field given twice: the last one read.
        let twice = format!(r#"{{"address": "{address}", "address": "x"}}"#);
        assert_eq!(raw(&twice).0, "Address");
        assert_eq!(
            raw("5"),
            (
                String::new(),
                vec![
                    "Error converting value 5 to type \
                     'RadixDlt.NetworkGateway.GatewayApiSdk.Model.\
                     StateEntityFungiblesPageRequest'. Path '', line 1, position 1."
                        .into()
                ]
            )
        );
        assert_eq!(
            raw("{ }"),
            (
                "address".into(),
                vec![
                    "Required property 'address' not found in JSON. Path '', line 1, position 3."
                        .into()
                ]
            )
        );
        assert_eq!(
            raw("{\n \"cursor\": null\n}").1,
            vec![
                "Required property 'address' not found in JSON. Path '', line 3, position 1."
                    .to_owned()
            ]
        );
        let (status, body) = post_raw(base, "/state/entity/page/non-fungible-vault/ids", "{}");
        assert_eq!(status, 400);
        let paths: Vec<&str> = body["details"]["validation_errors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["path"].as_str())
            .collect();
        assert_eq!(paths, ["address", "vault_address", "resource_address"]);
    });
}
