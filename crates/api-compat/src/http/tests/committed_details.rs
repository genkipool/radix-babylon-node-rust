//! `/transaction/committed-details`, against real mainnet transactions: what a node said of
//! each, the index's rows about what it touched, and what the mainnet Gateway answered.

use super::submit::{Api, EPOCH, TableRow};
use super::*;

mod internal_emitter;
mod no_subintents;

const ROUTE: &str = "/transaction/committed-details";

/// Past every version of the recorded answers.
pub(super) const LATE: u64 = 600_000_000;

/// The recorded index rows, and the cases.
pub(super) struct Recorded {
    pub(super) rows: Vec<TableRow>,
    pub(super) cases: Vec<Value>,
}

pub(super) fn recorded() -> Recorded {
    let path = radixd_testdata::mainnet_dir().join("../gateway-mainnet/committed-details.json.zst");
    let mut all: Value = serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
    let rows = all["rows"].as_array().unwrap().iter().map(|row| {
        let [name, key, value] = [0, 1, 2].map(|n| row[n].as_str().unwrap());
        let table = Table::ALL.into_iter().find(|t| t.cf_name() == name);
        let bytes = |text| hex::decode(text).unwrap();
        (table.unwrap(), bytes(key), bytes(value))
    });
    let rows = rows.collect();
    let Value::Array(cases) = all["cases"].take() else {
        panic!("no cases")
    };
    assert_eq!(cases.len(), 8);
    Recorded { rows, cases }
}

/// The node's answers for a case: where it is, what it did, the rounds before it.
fn answers(case: &Value) -> [Option<(u16, Value)>; 3] {
    ["status", "stream", "rounds"].map(|name| Some((200, case[name].clone())))
}

fn api_at(version: u64, rows: &[TableRow], answers: &[Option<(u16, Value)>]) -> Api {
    Api::over(
        rows,
        (version, EPOCH),
        NetworkDefinition::mainnet(),
        answers,
    )
}

/// What a node that has pruned everything before `first` answers when asked for some of it.
pub(super) fn pruned(first: u64) -> (u16, Value) {
    let message = format!(
        "History before state version {first} is pruned on this node; read older history from an \
         archive (Parquet export)"
    );
    (410, json!({"code": 410, "message": message}))
}

/// `value` without its null members, which this API leaves out.
pub(super) fn given(value: &Value) -> Value {
    match value {
        Value::Object(members) => members
            .iter()
            .filter(|(_, member)| !member.is_null())
            .map(|(name, member)| (name.clone(), given(member)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Array(items) => items.iter().map(given).collect::<Vec<_>>().into(),
        other => other.clone(),
    }
}

pub(super) fn version_of(case: &Value) -> u64 {
    case["gateway"]["state_version"].as_u64().unwrap()
}

/// The case that has `what` in the Gateway's answer.
fn case_with<'c>(cases: &'c [Value], what: &str) -> &'c Value {
    let mut cases = cases.iter();
    cases
        .find(|case| case["gateway"].to_string().contains(what))
        .unwrap()
}

#[tokio::test]
async fn transactions_are_told_as_by_the_gateway() {
    let recorded = recorded();
    let rows = &recorded.rows;
    for case in &recorded.cases {
        let version = version_of(case);
        let mut api = api_at(LATE, rows, &answers(case));
        let (status, answer) = api.post(ROUTE, case["request"].to_string()).await;
        assert_eq!(status, 200, "{version}: {answer}");
        assert_eq!(answer["ledger_state"]["state_version"], LATE);
        let want = given(&case["gateway"]);
        for (name, member) in want.as_object().unwrap() {
            assert_eq!(answer["transaction"][name], *member, "{version} {name}");
        }
        assert_eq!(answer["transaction"], want, "{version}");

        let (path, _, _) = api.asked.recv().await.unwrap();
        assert_eq!(path, "/core/transaction/status");
        let (path, body, within) = api.asked.recv().await.unwrap();
        assert_eq!(path, "/core/stream/transactions");
        assert_eq!(within.as_secs(), 10);
        assert_eq!(body["from_state_version"], version);
        assert_eq!(body["limit"], 1);
        let (_, body, _) = api.asked.recv().await.unwrap();
        assert_eq!(body["from_state_version"], version - 8);
        assert_eq!(body["limit"], 8);
        assert!(api.asked.try_recv().is_err());
    }
}

/// Each opt-in brings its member and no other; only the output comes without being asked for,
/// and only when there are no `opt_ins` at all: so does the mainnet Gateway.
#[tokio::test]
async fn only_what_is_asked_for_is_told_and_asked_of_the_node() {
    let recorded = recorded();
    let rows = &recorded.rows;
    let case = case_with(&recorded.cases, "subintent_details");
    let full = given(&case["gateway"]);
    let opt_ins: Vec<String> = case["request"]["opt_ins"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let asked_for = |opt_ins: Value| {
        let mut api = api_at(LATE, rows, &answers(case));
        let mut body = json!({"intent_hash": case["request"]["intent_hash"]});
        body["opt_ins"] = opt_ins;
        async move {
            let (status, mut answer) = api.post(ROUTE, body.to_string()).await;
            assert_eq!(status, 200);
            let _ = api.asked.recv().await;
            let (_, request, _) = api.asked.recv().await.unwrap();
            (answer["transaction"].take(), request)
        }
    };
    let least = json!({});
    let (bare, request) = asked_for(least.clone()).await;
    for name in ["manifest", "balance_changes"] {
        assert_eq!(request["transaction_format_options"][name], false);
    }
    assert_eq!(request["substate_format_options"]["typed"], false);
    assert_eq!(bare["receipt"], json!({"status": "CommittedSuccess"}));
    assert!(bare["subintent_details"][0]["manifest_instructions"].is_null());
    let (refused, _) = asked_for(json!({"receipt_output": false})).await;
    assert_eq!(refused, bare);
    let (absent, _) = asked_for(Value::Null).await;
    assert_eq!(absent["receipt"]["output"], full["receipt"]["output"]);
    assert_eq!(absent["receipt"].as_object().unwrap().len(), 2);

    for name in &opt_ins {
        let mut one = least.clone();
        one[name] = json!(true);
        let (answer, _) = asked_for(one).await;
        let member = match name.as_str() {
            "receipt_state_changes" => "state_updates",
            "detailed_events" => name,
            _ => name.strip_prefix("receipt_").unwrap_or(name),
        };
        let mut more = 0;
        for (of, all, without) in [
            (&answer, &full, &bare),
            (&answer["receipt"], &full["receipt"], &bare["receipt"]),
        ] {
            for (key, value) in of.as_object().unwrap() {
                if without[key].is_null() {
                    more += 1;
                    assert_eq!((key.as_str(), value), (member, &all[key]), "{name}");
                }
            }
        }
        // The fake node gives everything always, so what is not asked for shows here.
        assert_eq!(more, 1, "{name}");
    }
}

/// The mainnet Gateway's answers (recorded 2026-12-25).
#[tokio::test]
async fn a_hash_no_transaction_has_is_not_found_as_by_the_gateway() {
    let not_seen =
        json!({"intent_status": "NotSeen", "status_description": "d", "known_payloads": []});
    let mut api = api_at(LATE, &[], &[Some((200, not_seen))]);
    for (intent, asked) in [
        (
            "notarizedtransaction_rdx1dfwz5jt3zqzm8rwzztv3gk4ygm4en04c7hwfveeys74vnw4qrl7qsm8gd8",
            false,
        ),
        (
            "subtxid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qursf55szu",
            false,
        ),
        (
            "txid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qu5q9gll",
            false,
        ),
        (
            "TXID_RDX1ES8WLQJ7HWYLA08DW353PE42V46HG6WFS0RSUN9USPTCN9P6A08QAC0WVR",
            false,
        ),
        (
            "txid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurs04j8zg",
            true,
        ),
    ] {
        let body = json!({"intent_hash": intent}).to_string();
        let (status, mut answer) = api.post(ROUTE, body).await;
        assert!(answer["trace_id"].take().is_string());
        let want = json!({
            "message": "Transaction not found",
            "code": 404,
            "details": {"type": "TransactionNotFoundError", "intent_hash": intent},
            "trace_id": null,
        });
        assert_eq!((status, answer), (404, want));
        assert_eq!(api.asked.try_recv().is_ok(), asked, "{intent}");
    }
}

#[tokio::test]
async fn a_request_without_a_hash_of_the_network_is_refused_as_by_the_gateway() {
    let not_an_address = "'IntentHash' must be a valid Bech32M-encoded RadixAddress.";
    let mut api = api_at(LATE, &[], &[None]);
    for (body, path, error) in [
        (
            "{}",
            "intent_hash",
            "Required property 'intent_hash' not found in JSON. Path '', line 1, position 2.",
        ),
        (
            r#"{"intent_hash":null}"#,
            "IntentHash",
            "'Intent Hash' must not be empty.",
        ),
        (r#"{"intent_hash":""}"#, "IntentHash", not_an_address),
        (r#"{"intent_hash":5}"#, "IntentHash", not_an_address),
        (
            r#"{"intent_hash":"txid_tdx_2_14s52mqgn4r3wdefrceej9a9trtq395kt9c87etzdxktvqjwhtdgqf40gjr"}"#,
            "IntentHash",
            "'IntentHash' doesn't belong to this network. Expected network Hrp suffix: rdx",
        ),
    ] {
        let (status, answer) = api.post(ROUTE, body.to_owned()).await;
        assert_eq!(status, 400, "{body}");
        let errors = &answer["details"]["validation_errors"];
        assert_eq!(*errors, json!([{"path": path, "errors": [error]}]));
    }
    assert!(api.asked.try_recv().is_err(), "the node is not asked");
}

#[tokio::test]
async fn a_transaction_after_the_indexs_version_is_not_found_yet() {
    let recorded = recorded();
    let rows = &recorded.rows;
    let case = &recorded.cases[0];
    let version = version_of(case);
    for (at, want) in [(version - 1, 404), (version, 200)] {
        let api = api_at(at, rows, &answers(case));
        let (status, _) = api.post(ROUTE, case["request"].to_string()).await;
        assert_eq!(status, want);
    }
}

/// The index's own round is told when it has it; the node is not asked for it then.
#[tokio::test]
async fn the_round_is_the_indexs_when_it_keeps_it() {
    let recorded = recorded();
    let case = &recorded.cases[0];
    let version = version_of(case);
    let mut api = api_at(version, &recorded.rows, &answers(case));
    let (_, answer) = api.post(ROUTE, case["request"].to_string()).await;
    assert_eq!(answer["transaction"]["epoch"], EPOCH);
    assert_eq!(answer["transaction"]["round"], 4);
    for _ in 0..2 {
        assert!(api.asked.recv().await.is_some());
    }
    assert!(api.asked.try_recv().is_err());
}

/// Rounds are looked for further and further back, to the ledger's start.
#[tokio::test]
async fn a_round_far_back_is_found_and_a_lost_one_is_an_error() {
    let recorded = recorded();
    let rows = &recorded.rows;
    let case = &recorded.cases[0];
    let version = version_of(case);
    let [status, stream, rounds] = answers(case);
    let none = Some((200, json!({"transactions": []})));
    let far = [
        status.clone(),
        stream.clone(),
        none.clone(),
        none.clone(),
        rounds,
        // It gives eight of the 512, is asked for the rest, and has no more.
        none.clone(),
    ];
    let mut api = api_at(LATE, rows, &far);
    let (code, answer) = api.post(ROUTE, case["request"].to_string()).await;
    assert_eq!(code, 200);
    assert_eq!(answer["transaction"]["round"], case["gateway"]["round"]);
    let mut looks = Vec::new();
    while let Ok((_, body, _)) = api.asked.try_recv() {
        looks.push((body["from_state_version"].clone(), body["limit"].clone()));
    }
    let look = |from: u64, limit: u64| (json!(from), json!(limit));
    assert_eq!(version, 685);
    let want = [look(677, 8), look(613, 64), look(101, 512), look(109, 504)];
    assert_eq!(looks[2..], want);

    let mut api = api_at(LATE, rows, &[status, stream, none]);
    let (code, _) = api.post(ROUTE, case["request"].to_string()).await;
    assert_eq!(code, 500);
    let looks = std::iter::from_fn(|| api.asked.try_recv().ok()).count();
    assert_eq!(looks, 6, "to version 1 and no further");
}

/// Next to where a node that prunes starts, the round is looked for from there on.
#[tokio::test]
async fn a_round_is_looked_for_only_among_what_a_pruned_node_has() {
    let recorded = recorded();
    let case = &recorded.cases[0];
    let [status, stream, rounds] = answers(case);
    let none = Some((200, json!({"transactions": []})));
    assert_eq!(version_of(case), 685);
    for (first, then, code, looks) in [
        (680, rounds, 200, vec![(677, 8), (680, 5)]),
        (680, none.clone(), 500, vec![(677, 8), (680, 5)]),
        // It has nothing before the transaction, or says what cannot be.
        (685, none.clone(), 500, vec![(677, 8)]),
        (677, none, 500, vec![(677, 8)]),
    ] {
        let said = [status.clone(), stream.clone(), Some(pruned(first)), then];
        let mut api = api_at(LATE, &recorded.rows, &said);
        let (given, _) = api.post(ROUTE, case["request"].to_string()).await;
        assert_eq!(given, code, "{first}");
        let asked = std::iter::from_fn(|| api.asked.try_recv().ok()).skip(2);
        let asked = asked.map(|(_, body, _)| {
            let number = |name: &str| body[name].as_u64().unwrap();
            (number("from_state_version"), number("limit"))
        });
        assert_eq!(asked.collect::<Vec<_>>(), looks, "{first}");
    }
}

#[tokio::test]
async fn an_answer_that_does_not_read_is_an_error() {
    let recorded = recorded();
    let rows = &recorded.rows;
    let case = &recorded.cases[2];
    let [status, stream, rounds] = answers(case);
    let ok = |body: Value| Some((200, body));
    let without = |path: &str, value: Value| {
        let mut stream = case["stream"].clone();
        *stream.pointer_mut(path).unwrap() = value;
        ok(stream)
    };
    let receipt = "/transactions/0/receipt";
    let of_type = format!("{receipt}/events/0/type/type_reference/full_type_id");
    let notarized = "/transactions/0/ledger_transaction/notarized_transaction/payload_hex";
    for bad in [
        None,
        Some((500, json!({"message": "m"}))),
        Some((410, case["stream"].clone())),
        ok(json!([])),
        ok(json!({"transactions": []})),
        without(&format!("{receipt}/status"), json!("Other")),
        without(&format!("{receipt}/fee_summary"), Value::Null),
        without(&format!("{receipt}/events/0/data/hex"), json!("5c")),
        without(&format!("{of_type}/schema_hash"), json!("5c")),
        without(&format!("{of_type}/entity_address"), json!("nobody")),
        without(notarized, json!("5c")),
        without(
            &format!("{receipt}/events/0/type/type_reference"),
            Value::Null,
        ),
    ] {
        let api = api_at(LATE, rows, &[status.clone(), bad.clone(), rounds.clone()]);
        let (code, answer) = api.post(ROUTE, case["request"].to_string()).await;
        assert_eq!(code, 500);
        assert_eq!(answer["details"]["type"], "InternalServerError");
    }
    // Nor without the index's rows.
    let api = api_at(LATE, &[], &[status, stream, rounds]);
    let (code, _) = api.post(ROUTE, case["request"].to_string()).await;
    assert_eq!(code, 500);
}
