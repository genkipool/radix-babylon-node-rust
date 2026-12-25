//! `/transaction/subintent-status`, over an index that holds what a test says.

use radix_transactions::prelude::{
    SubintentHash, TransactionHashBech32Decoder, TransactionIntentHash,
};
use radixd_index_store::subintent_value;

use super::submit::{Api, EPOCH, TableRow};
use super::*;

const ROUTE: &str = "/transaction/subintent-status";
/// The index's version: past every version of the recorded answers.
const LATE: u64 = 600_000_000;

/// What the Stokenet Gateway answered of committed subintents (2026-12-07).
fn recorded() -> Vec<Value> {
    let file = include_str!("subintent_status_committed.json");
    let cases: Vec<Value> = serde_json::from_str(file).unwrap();
    assert_eq!(cases.len(), 12);
    cases
}

/// The row an index that followed the ledger holds of `case`.
fn row(case: &Value) -> TableRow {
    let stokenet = NetworkDefinition::stokenet();
    let decoder = TransactionHashBech32Decoder::new(&stokenet);
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    let subintent: SubintentHash = decoder
        .validate_and_decode(&text(&case["subintent_hash"]))
        .unwrap();
    let gateway = &case["gateway"];
    let intent: TransactionIntentHash = decoder
        .validate_and_decode(&text(&gateway["finalized_at_transaction_intent_hash"]))
        .unwrap();
    let version = gateway["finalized_at_state_version"].as_u64().unwrap();
    let value = subintent_value(version, &intent.0.0);
    (Table::Subintent, subintent.0.0.to_vec(), value)
}

fn unknown() -> Value {
    json!({
        "subintent_status": "Unknown",
        "subintent_status_description":
            "The gateway has not seen the subintent committed as a success, but otherwise, its \
             status is unknown. It may not exist, it may have expired, it may still be possible \
             for it to commit as a success. Note that, unlike transaction intents, subintents can \
             commit as a failure 0 or more times and still commit as a success.",
    })
}

/// The answer to `body`, without the ledger state, which is the index's.
async fn asked(api: &Api, body: &Value) -> (u16, Value) {
    let (status, mut answer) = api.post(ROUTE, body.to_string()).await;
    if status == 200 {
        let state = answer.as_object_mut().unwrap().remove("ledger_state");
        let state = state.unwrap();
        assert_eq!(state["state_version"], LATE);
        assert_eq!(state["epoch"], EPOCH);
    }
    (status, answer)
}

#[tokio::test]
async fn a_committed_subintent_is_answered_as_by_the_gateway() {
    let cases = recorded();
    let rows: Vec<_> = cases.iter().map(row).collect();
    let mut api = Api::over(&rows, (LATE, EPOCH), NetworkDefinition::stokenet(), &[None]);
    for case in &cases {
        let body = json!({"subintent_hash": case["subintent_hash"]});
        assert_eq!(asked(&api, &body).await, (200, case["gateway"].clone()));
    }
    // By its exact text only, and nothing is asked of the node.
    let upper = cases[0]["subintent_hash"].as_str().unwrap().to_uppercase();
    let body = json!({"subintent_hash": upper});
    assert_eq!(asked(&api, &body).await, (200, unknown()));
    assert!(api.asked.try_recv().is_err());
}

/// The mainnet Gateway's answers (recorded 2026-12-25).
#[tokio::test]
async fn a_hash_that_is_not_of_a_subintent_is_refused_or_unknown_as_by_the_gateway() {
    let mainnet = NetworkDefinition::mainnet();
    // A row by the same bytes the hashes below stand for: only a subintent's name finds it.
    let row = (Table::Subintent, vec![7; 32], subintent_value(5, &[8; 32]));
    let api = Api::over(&[row], (LATE, EPOCH), mainnet, &[None]);
    let not_an_address = "'SubintentHash' must be a valid Bech32M-encoded RadixAddress.";
    for (body, path, error) in [
        (
            json!({}),
            "subintent_hash",
            "Required property 'subintent_hash' not found in JSON. Path '', line 1, position 2.",
        ),
        (
            json!({"subintent_hash": null}),
            "SubintentHash",
            "'Subintent Hash' must not be empty.",
        ),
        (
            json!({"subintent_hash": ""}),
            "SubintentHash",
            not_an_address,
        ),
        (
            json!({"subintent_hash": "x"}),
            "SubintentHash",
            not_an_address,
        ),
        (
            json!({"subintent_hash": 5}),
            "SubintentHash",
            not_an_address,
        ),
        (
            json!({"subintent_hash":
                "txid_rdx1es8wlqj7hwyla08dw353pe42v46hg6wfs0rsun9usptcn9p6a08qac0wvq"}),
            "SubintentHash",
            not_an_address,
        ),
        (
            json!({"subintent_hash":
                " txid_rdx1es8wlqj7hwyla08dw353pe42v46hg6wfs0rsun9usptcn9p6a08qac0wvr"}),
            "SubintentHash",
            not_an_address,
        ),
        (
            json!({"subintent_hash":
                "subtxid_rdx1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq"}),
            "SubintentHash",
            not_an_address,
        ),
        (
            json!({"subintent_hash":
                "txid_tdx_2_14s52mqgn4r3wdefrceej9a9trtq395kt9c87etzdxktvqjwhtdgqf40gjr"}),
            "SubintentHash",
            "'SubintentHash' doesn't belong to this network. Expected network Hrp suffix: rdx",
        ),
    ] {
        let (status, answer) = asked(&api, &body).await;
        assert_eq!(status, 400, "{body}");
        let errors = &answer["details"]["validation_errors"];
        assert_eq!(*errors, json!([{"path": path, "errors": [error]}]));
    }
    for other in [
        "notarizedtransaction_rdx1dfwz5jt3zqzm8rwzztv3gk4ygm4en04c7hwfveeys74vnw4qrl7qsm8gd8",
        "txid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurs04j8zg",
        "txid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qu5q9gll",
        "TXID_RDX1ES8WLQJ7HWYLA08DW353PE42V46HG6WFS0RSUN9USPTCN9P6A08QAC0WVR",
    ] {
        let body = json!({"subintent_hash": other});
        assert_eq!(asked(&api, &body).await, (200, unknown()), "{other}");
    }
    // Another ledger state asked for changes nothing: the request has no such field.
    let sevens = "subtxid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qursf55szu";
    let body = json!({"subintent_hash": sevens, "at_ledger_state": {"state_version": 5}});
    let (status, found) = asked(&api, &body).await;
    assert_eq!(
        (status, &found["finalized_at_state_version"]),
        (200, &json!(5))
    );
}

#[tokio::test]
async fn one_the_index_does_not_hold_is_unknown_and_a_row_that_does_not_read_an_error() {
    let mainnet = NetworkDefinition::mainnet;
    let sevens = "subtxid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qursf55szu";
    let body = json!({"subintent_hash": sevens});
    let api = Api::at((LATE, EPOCH), mainnet(), &[None]);
    assert_eq!(asked(&api, &body).await, (200, unknown()));
    let short = (Table::Subintent, vec![7; 32], vec![0; 39]);
    let api = Api::over(&[short], (LATE, EPOCH), mainnet(), &[None]);
    let (status, answer) = asked(&api, &body).await;
    assert_eq!(status, 500);
    assert_eq!(answer["details"]["type"], "InternalServerError");
}
