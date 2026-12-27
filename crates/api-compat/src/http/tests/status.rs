//! `/transaction/status`, against a node that answers what a test says.

use radix_common::types::Epoch;
use radix_transactions::model::TransactionPayload as _;
use radix_transactions::prelude::{
    HasNotarizedTransactionHash as _, HasTransactionIntentHash as _, TransactionHashBech32Encoder,
};
use radix_transactions::validation::TransactionValidator;

use super::submit::{Api, EPOCH, accepted, notarized, refused};
use super::*;

/// Past every version of the recorded answers.
const LATE: u64 = 600_000_000;

fn recorded() -> Vec<Value> {
    let cases: Vec<Value> = serde_json::from_str(include_str!("status_committed.json")).unwrap();
    assert!(cases.len() >= 6);
    cases
}

fn not_seen() -> Option<(u16, Value)> {
    let body = json!({"intent_status": "NotSeen", "status_description": "d", "known_payloads": []});
    Some((200, body))
}

fn unknown() -> Value {
    json!({
        "status": "Unknown",
        "intent_status": "Unknown",
        "intent_status_description":
            "No information is known about the possible outcome of this transaction.",
        "known_payloads": [],
    })
}

/// The status of `intent`, without the ledger state, which is the index's.
async fn status(api: &Api, intent: &str) -> (u16, Value) {
    let body = json!({"intent_hash": intent}).to_string();
    let (status, mut answer) = api.post("/transaction/status", body).await;
    if status == 200 {
        let state = answer.as_object_mut().unwrap().remove("ledger_state");
        assert!(state.unwrap()["proposer_round_timestamp"].is_string());
    }
    (status, answer)
}

/// What the mainnet Gateway answered (2026-12-05), from what a mainnet node says of each.
#[tokio::test]
async fn a_committed_intent_is_answered_as_by_the_gateway() {
    for case in recorded() {
        let node = [Some((200, case["node"].clone()))];
        let mut api = Api::at((LATE, EPOCH), NetworkDefinition::mainnet(), &node);
        let intent = case["intent_hash"].as_str().unwrap();
        assert_eq!(status(&api, intent).await, (200, case["gateway"].clone()));
        let (path, body, within) = api.asked.recv().await.unwrap();
        assert_eq!(path, "/core/transaction/status");
        assert_eq!(within.as_secs(), 5);
        assert_eq!(body["network"], "mainnet");
        assert_eq!(body["intent_hash"].as_str().unwrap().len(), 64);
    }
}

#[tokio::test]
async fn what_the_node_committed_after_the_indexs_version_is_not_so_yet() {
    let case = &recorded()[0];
    let version = case["gateway"]["committed_state_version"].as_u64().unwrap();
    let intent = case["intent_hash"].as_str().unwrap();
    for (at, seen) in [(version - 1, false), (version, true)] {
        let node = [Some((200, case["node"].clone()))];
        let api = Api::at((at, EPOCH), NetworkDefinition::mainnet(), &node);
        let want = if seen {
            case["gateway"].clone()
        } else {
            unknown()
        };
        assert_eq!(status(&api, intent).await, (200, want));
    }
}

/// The mainnet Gateway's answers (recorded 2026-12-25).
#[tokio::test]
async fn a_hash_that_is_not_of_an_intent_is_refused_or_unknown_as_by_the_gateway() {
    let not_an_address = "'IntentHash' must be a valid Bech32M-encoded RadixAddress.";
    let mut api = Api::at((LATE, EPOCH), NetworkDefinition::mainnet(), &[not_seen()]);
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
        (r#"{"intent_hash":"x"}"#, "IntentHash", not_an_address),
        (r#"{"intent_hash":5}"#, "IntentHash", not_an_address),
        (
            r#"{"intent_hash":"txid_tdx_2_14s52mqgn4r3wdefrceej9a9trtq395kt9c87etzdxktvqjwhtdgqf40gjr"}"#,
            "IntentHash",
            "'IntentHash' doesn't belong to this network. Expected network Hrp suffix: rdx",
        ),
    ] {
        let (status, answer) = api.post("/transaction/status", body.to_owned()).await;
        assert_eq!(status, 400, "{body}");
        let errors = &answer["details"]["validation_errors"];
        assert_eq!(*errors, json!([{"path": path, "errors": [error]}]));
    }
    for other in [
        "notarizedtransaction_rdx1dfwz5jt3zqzm8rwzztv3gk4ygm4en04c7hwfveeys74vnw4qrl7qsm8gd8",
        "subtxid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qursf55szu",
        "txid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qu5q9gll",
        "TXID_RDX1ES8WLQJ7HWYLA08DW353PE42V46HG6WFS0RSUN9USPTCN9P6A08QAC0WVR",
    ] {
        assert_eq!(status(&api, other).await, (200, unknown()), "{other}");
    }
    assert!(api.asked.try_recv().is_err(), "the node is not asked");
    let intent = "txid_rdx1qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurswpc8qurs04j8zg";
    assert_eq!(status(&api, intent).await, (200, unknown()));
    let (_, body, _) = api.asked.recv().await.unwrap();
    assert_eq!(body["intent_hash"], "07".repeat(32));
}

#[tokio::test]
async fn without_the_nodes_word_it_is_an_error_and_not_unknown() {
    let intent = recorded()[0]["intent_hash"].clone();
    let intent = intent.as_str().unwrap();
    let ok = |body: Value| Some((200, body));
    for silent in [
        None,
        Some((500, json!({"message": "m"}))),
        Some((400, json!({"message": "needs an index"}))),
        ok(json!([])),
        ok(json!({"intent_status": "CommittedSuccess"})),
        ok(json!({"intent_status": "CommittedSuccess", "known_payloads": [{"status": "s"}]})),
        ok(json!({"intent_status": "CommittedSuccess", "known_payloads": [{"state_version": 5}]})),
    ] {
        let api = Api::at(
            (LATE, EPOCH),
            NetworkDefinition::mainnet(),
            std::slice::from_ref(&silent),
        );
        let (status, answer) = status(&api, intent).await;
        assert_eq!(status, 500, "{silent:?}");
        assert_eq!(answer["details"]["type"], "InternalServerError");
    }
}

/// A transaction submitted here is followed from its submission to its commit.
#[tokio::test]
async fn a_submitted_transaction_is_known_until_it_is_committed() {
    let stokenet = NetworkDefinition::stokenet();
    let (start, end) = (EPOCH, EPOCH + 5);
    let transaction = notarized(&stokenet, start, end);
    assert_eq!(
        transaction.signed_intent.intent.header.end_epoch_exclusive,
        Epoch::of(end)
    );
    let raw = transaction.to_raw().unwrap();
    let validator = TransactionValidator::new_with_latest_config(&stokenet);
    let checked = transaction.prepare_and_validate(&validator).unwrap();
    let encoder = TransactionHashBech32Encoder::new(&stokenet);
    let intent = encoder
        .encode(&checked.prepared.transaction_intent_hash())
        .unwrap();
    let payload = encoder
        .encode(&checked.prepared.notarized_transaction_hash())
        .unwrap();
    let committed = json!({
        "intent_status": "CommittedSuccess",
        "known_payloads": [
            {"payload_hash_bech32m": payload, "state_version": 47, "status": "CommittedSuccess"},
        ],
    });
    let answers = [accepted(), not_seen(), Some((200, committed))];
    let api = Api::at((47, EPOCH), stokenet.clone(), &answers);
    assert_eq!(api.submit(&hex::encode(&raw)).await.0, 200);
    let (_, pending) = status(&api, &intent).await;
    assert_eq!(pending["intent_status"], "Pending");
    assert_eq!(pending["permanently_rejects_at_epoch"], end);
    let item = &pending["known_payloads"][0];
    assert_eq!(item["payload_hash"], payload);
    assert_eq!(item["handling_status"], "HandlingSubmission");
    let (_, done) = status(&api, &intent).await;
    assert_eq!(done["intent_status"], "CommittedSuccess");
    assert_eq!(done["committed_state_version"], 47);
    assert_eq!(done["known_payloads"].as_array().unwrap().len(), 1);

    let api = Api::at((47, EPOCH), stokenet, &[refused(true), not_seen()]);
    assert_eq!(api.submit(&hex::encode(&raw)).await.0, 400);
    let (_, refused) = status(&api, &intent).await;
    let item = &refused["known_payloads"][0];
    assert_eq!(item["payload_status"], "PermanentlyRejected");
    assert_eq!(item["error_message"], "no fee");
}
