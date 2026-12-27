use super::dotnet::double_to_int64;
use super::*;
use crate::shapes::{self, Shape};
use crate::validation::Context;
use serde_json::{Value, json};

const MAINNET: Context<'static> = Context {
    hrp_suffix: "rdx",
    now_ms: 1_796_000_000_000,
};

/// The Gateway's answer to `body` as `T`: the model, or each ModelState key and its errors.
fn read<T: Shape>(body: &str) -> Result<Value, ModelErrors> {
    shapes::read::<T>(body.as_bytes(), &MAINNET)
}

/// The Gateway's answers (mainnet, 1.10.7) to odd bodies on every route, recorded with
/// `newtonsoft_probe.py` (`key_json` cases with `keyjson_probe.py`; escapes, numbers, literals,
/// comments and nesting, labelled `reader …`, with `reader_probe.py` on 2026-12-15; those of
/// `/stream/transactions` on 2026-12-26): the errors it
/// listed (in its order), or null where it read the body.
static GATEWAY_ANSWERS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    radixd_testdata::text("gateway-mainnet/request-answers.jsonl").unwrap()
});

/// The route's request type, read from `body`.
fn read_for(route: &str, body: &str) -> Option<Result<Value, ModelErrors>> {
    if route == "/stream/transactions" {
        return Some(read::<shapes::StreamTransactionsRequest>(body));
    }
    Some(match route.strip_prefix("/state/")? {
        "entity/page/fungibles" => read::<shapes::StateEntityFungiblesPageRequest>(body),
        "entity/page/fungible-vaults" => {
            read::<shapes::StateEntityFungibleResourceVaultsPageRequest>(body)
        }
        "entity/page/non-fungibles" => read::<shapes::StateEntityNonFungiblesPageRequest>(body),
        "entity/page/non-fungible-vaults" => {
            read::<shapes::StateEntityNonFungibleResourceVaultsPageRequest>(body)
        }
        "entity/page/non-fungible-vault/ids" => {
            read::<shapes::StateEntityNonFungibleIdsPageRequest>(body)
        }
        "non-fungible/location" => read::<shapes::StateNonFungibleLocationRequest>(body),
        "non-fungible/data" => read::<shapes::StateNonFungibleDataRequest>(body),
        "non-fungible/ids" => read::<shapes::StateNonFungibleIdsRequest>(body),
        "key-value-store/keys" => read::<shapes::StateKeyValueStoreKeysRequest>(body),
        "key-value-store/data" => read::<shapes::StateKeyValueStoreDataRequest>(body),
        "entity/page/metadata" => read::<shapes::StateEntityMetadataPageRequest>(body),
        "entity/details" => read::<shapes::StateEntityDetailsRequest>(body),
        "account/page/resource-preferences" => {
            read::<shapes::StateAccountResourcePreferencesPageRequest>(body)
        }
        "account/page/authorized-depositors" => {
            read::<shapes::StateAccountAuthorizedDepositorsPageRequest>(body)
        }
        _ => return None,
    })
}

#[test]
fn every_recorded_gateway_answer_comes_out_the_same() {
    let (mut same, mut different) = (0, Vec::new());
    for line in GATEWAY_ANSWERS.lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let route = case["route"].as_str().unwrap();
        let ours = read_for(route, case["body"].as_str().unwrap()).unwrap();
        let expected: Option<ModelErrors> = case["errors"].as_array().map(|list| {
            list.iter()
                .map(|e| {
                    let errors = e["errors"].as_array().unwrap();
                    (
                        e["path"].as_str().unwrap().to_owned(),
                        errors
                            .iter()
                            .map(|m| m.as_str().unwrap().to_owned())
                            .collect(),
                    )
                })
                .collect()
        });
        // A path "?" is the Gateway's refusal after reading (an epoch beyond the ledger): the
        // body itself read.
        let read_then_refused = expected
            .as_ref()
            .is_some_and(|e| e.iter().any(|(path, _)| path == "?"));
        let got = ours.err();
        if got == expected || (read_then_refused && got.is_none()) {
            same += 1;
        } else {
            different.push(format!("{route} {}: ours {got:?}", case["label"]));
        }
    }
    assert_eq!(different, Vec::<String>::new());
    assert_eq!(same, GATEWAY_ANSWERS.lines().count());
}

/// The model as read, for `body` as a fungibles page request.
fn model(body: &str) -> Value {
    read::<shapes::StateEntityFungiblesPageRequest>(body).unwrap()
}

const ACCOUNT: &str = "account_rdx128qs0ljtlph8tlzwhet4k48r7y8s6ycsp7s0n6lsxj4406v76wr8wt";

#[test]
fn values_are_converted_as_newtonsoft_converts_them() {
    let with = |rest: &str| model(&format!(r#"{{"address": "{ACCOUNT}", {rest}}}"#));
    // Int32 from text; Int64 rounded half to even, and from text or a boolean.
    assert_eq!(with(r#""limit_per_page": "10""#)["limit_per_page"], 10);
    assert_eq!(
        with(r#""at_ledger_state": {"state_version": 2.5}"#)["at_ledger_state"]["state_version"],
        2
    );
    assert_eq!(
        with(r#""at_ledger_state": {"state_version": " 7 "}"#)["at_ledger_state"]["state_version"],
        7
    );
    assert_eq!(
        with(r#""at_ledger_state": {"state_version": true}"#)["at_ledger_state"]["state_version"],
        1
    );
    // Enums by name in any case, by number, or as flags; an empty text is null.
    assert_eq!(
        with(r#""aggregation_level": " vault ""#)["aggregation_level"],
        2
    );
    let details = read::<shapes::StateEntityDetailsRequest>(&format!(
        r#"{{"addresses": ["{ACCOUNT}"], "aggregation_level": "Vault,Global"}}"#
    ));
    assert_eq!(details.unwrap()["aggregation_level"], 3);
    assert_eq!(
        with(r#""aggregation_level": """#)["aggregation_level"],
        Value::Null
    );
    // Strings in a list from any scalar.
    assert_eq!(
        with(r#""opt_ins": {"explicit_metadata": [1, true, 1.5]}"#)["opt_ins"]["explicit_metadata"],
        json!(["1", "true", "1.5"])
    );
}

#[test]
fn bodies_are_read_leniently() {
    // Names in any case, single quotes, bare names, comments, a trailing comma, junk after
    // the object; a name given twice is the last one read.
    let body = format!("{{'ADDRESS': 'x', /* c */ address: '{ACCOUNT}', limit_per_page: 5,}} junk");
    let read = model(&body);
    assert_eq!(
        (read["address"].as_str(), &read["limit_per_page"]),
        (Some(ACCOUNT), &json!(5))
    );
}

#[test]
fn model_state_keys_are_listed_breadth_first_by_length_then_name() {
    let errors = |keys: &[&str]| {
        model_state_order(
            keys.iter()
                .map(|k| ((*k).to_owned(), "e".to_owned()))
                .collect(),
        )
        .into_iter()
        .map(|(key, _)| key)
        .collect::<Vec<_>>()
    };
    assert_eq!(
        errors(&[
            "AtLedgerState.StateVersion",
            "Address",
            "Cursor",
            "",
            "AtLedgerState",
            "address"
        ]),
        [
            "",
            "Cursor",
            "Address",
            "AtLedgerState",
            "AtLedgerState.StateVersion"
        ]
    );
    assert_eq!(
        errors(&["keys[10]", "keys[2]", "keys", "keys[2].key_hex"]),
        ["keys", "keys[2]", "keys[10]", "keys[2].key_hex"]
    );
}

#[test]
fn a_date_reads_to_the_millisecond_with_its_offset() {
    // 2025-12-08T22:56:07Z.
    let base = 1_765_234_567_000;
    assert_eq!(date_ms("2025-12-08T22:56:07Z"), Some(base));
    assert_eq!(date_ms("2025-12-08T22:56:07.8Z"), Some(base + 800));
    assert_eq!(date_ms("2025-12-08T22:56:07.89Z"), Some(base + 890));
    assert_eq!(date_ms("2025-12-08T22:56:07.890Z"), Some(base + 890));
    // .NET keeps ticks (7 digits); a round timestamp is whole milliseconds: cut, not rounded.
    assert_eq!(date_ms("2025-12-08T22:56:07.8909999Z"), Some(base + 890));
    assert_eq!(date_ms("2025-12-08T23:56:07.890+01:00"), Some(base + 890));
    assert_eq!(date_ms("2025-12-08 22:56:07"), Some(base));
    assert_eq!(
        date_ms("2025-12-08"),
        Some(base - (22 * 3600 + 56 * 60 + 7) * 1000)
    );
    assert_eq!(date_ms("2025-12-08T22:56:07.8x"), None);
    assert_eq!(date_ms("2025-02-29"), None);
}

/// The offsets the mainnet Gateway takes and refuses (asked on 2026-12-27).
#[test]
fn an_offset_has_at_most_14_hours_and_under_60_minutes() {
    let at = |offset: &str| date_ms(&format!("2024-10-01T00:00:00{offset}"));
    let utc = at("Z").unwrap();
    for (offset, minutes) in [
        ("+14:00", 840),
        ("-14:00", -840),
        ("+1400", 840),
        ("+05:59", 359),
        ("+5:00", 300),
        ("+05", 300),
        ("+0530", 330),
        ("+530", 330),
        ("+05:3", 303),
    ] {
        assert_eq!(at(offset), Some(utc - minutes * 60_000), "{offset}");
    }
    for offset in [
        "+14:01",
        "+15:00",
        "+24:00",
        "+100:00",
        "+05:60",
        "+0560",
        "+05:030",
        "+005:00",
        "+05:",
        "+00000",
        "+",
        "+-5:00",
        "+ 5:00",
        "+05:30:00",
        "Z0",
        "+9223372036854775807:00",
        "-9223372036854775807:00",
        "+00:9223372036854775807",
    ] {
        assert_eq!(at(offset), None, "{offset}");
    }
    assert_eq!(date_ms("9999-12-31T23:59:59-01:00"), None);
    assert!(date_ms("9999-12-31T23:59:59Z").is_some());
    assert!(date_ms("0001-01-01T00:00:00+01:00").is_some());
}

/// Where the Gateway answers 500 (docs/OFFICIAL-ISSUES.md: a key 32 segments deep is left out
/// of ModelState's validity and one deeper throws), radixd answers 400 with every error, as the
/// Gateway does when another error comes with them.
#[test]
fn nesting_past_max_depth_is_a_400_with_every_error() {
    let deep = |n: usize, inner: &str| format!("{}{inner}{}", "[".repeat(n), "]".repeat(n));
    let only = read::<shapes::StateEntityFungiblesPageRequest>(&format!(
        r#"{{"address":"{ACCOUNT}","x":{}}}"#,
        deep(33, "")
    ))
    .unwrap_err();
    let key = format!("x{}", "[0]".repeat(31));
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].0, key);
    assert!(only[0].1[0].starts_with("The reader's MaxDepth of 32 has been exceeded."));
    // An error deeper than the limit, after it: both listed (the Gateway's 500 again).
    let more = read::<shapes::StateEntityFungiblesPageRequest>(&format!(
        r#"{{"address":"{ACCOUNT}","x":{}}}"#,
        deep(33, "1 2")
    ))
    .unwrap_err();
    assert_eq!(more.len(), 2, "{more:?}");
    assert_eq!(more[0].0, key);
    assert!(more[1].0.starts_with(&key) && more[1].0.len() > key.len());
    // One level less reads, as the Gateway reads it.
    assert!(
        read::<shapes::StateEntityFungiblesPageRequest>(&format!(
            r#"{{"address":"{ACCOUNT}","x":{}}}"#,
            deep(31, "")
        ))
        .is_ok()
    );
}

#[path = "fuzz_tests.rs"]
mod fuzz;

#[test]
fn doubles_round_as_convert_to_int64_does() {
    assert_eq!(double_to_int64(2.5), Some(2));
    assert_eq!(double_to_int64(3.5), Some(4));
    assert_eq!(double_to_int64(-2.5), Some(-2));
    // -2^63 is the lowest long; 2^63 is one past the highest, which no double below it reaches
    // closer than 1024.
    assert_eq!(
        double_to_int64(-9_223_372_036_854_775_808.0),
        Some(i64::MIN)
    );
    assert_eq!(double_to_int64(9_223_372_036_854_775_808.0), None);
    assert_eq!(
        double_to_int64(9_223_372_036_854_774_784.0),
        Some(9_223_372_036_854_774_784)
    );
    assert_eq!(double_to_int64(-9_223_372_036_854_777_856.0), None);
    assert_eq!(double_to_int64(f64::NAN), None);
    assert_eq!(double_to_int64(f64::INFINITY), None);
    assert_eq!(double_to_int64(f64::NEG_INFINITY), None);
}

#[test]
fn a_text_holds_one_object_and_nothing_after_it() {
    const ONE: Class = Class {
        name: "One",
        creator: true,
        fields: &[shapes::field("n", Ty::Int64)],
    };
    let read = |text: &str| bind_whole(text.as_bytes(), &ONE);
    for good in [
        r#"{"n":1}"#,
        " {\"n\":1} \r\n\t",
        "{'N':1}/* a */ // b",
        r#"{"n":2,"n":1,"m":[3]}"#,
    ] {
        assert_eq!(read(good), Some(json!({"n": 1})), "{good}");
    }
    assert_eq!(read("{}"), Some(json!({})));
    for bad in [
        "",
        "null",
        "1",
        "[]",
        r#"{"n":1"#,
        r#"{"n":1} x"#,
        r#"{"n":1}{}"#,
        r#"{"n":1}/"#,
        r#"{"n":"x"}"#,
        r#"{"n":1}/* a"#,
    ] {
        assert_eq!(read(bad), None, "{bad}");
    }
}

/// A class with no required property stops at its first error, as the mainnet Gateway did
/// (2026-12-26); one with a required property goes on.
#[test]
fn a_request_without_required_properties_stops_at_its_first_error() {
    fn failed<T: Shape>(body: &str) -> Vec<String> {
        let errors = bind(body.as_bytes(), T::CLASS).unwrap_err();
        errors.into_iter().map(|(key, _)| key).collect()
    }
    let two = r#"{"limit_per_page": "x","cursor":[1]}"#;
    let at = r#"{"cursor":[1],"at_ledger_state":5}"#;
    assert_eq!(
        failed::<shapes::ResourceHoldersRequest>(two),
        ["limit_per_page"]
    );
    assert_eq!(
        failed::<shapes::StreamTransactionsRequest>(two),
        ["limit_per_page"]
    );
    assert_eq!(failed::<shapes::StateValidatorsListRequest>(at), ["cursor"]);
    let uptime = r#"{"validator_addresses":5,"at_ledger_state":5}"#;
    let uptime = failed::<shapes::ValidatorsUptimeRequest>(uptime);
    assert_eq!(uptime, ["validator_addresses"]);
    assert!(failed::<shapes::EntitiesByRoleRequirementPageRequest>(two).len() > 1);
}
