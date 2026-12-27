//! The transaction previews, against a node that answers what a test says.

use std::sync::Mutex;
use std::time::Duration;

use super::*;
use crate::http::{CoreApi, NodeAnswer};

/// Answers every request alike and keeps what it was asked.
#[derive(Debug)]
struct FakeNode {
    answer: Option<(u16, Value)>,
    asked: Mutex<Vec<(String, Value)>>,
}

impl CoreApi for FakeNode {
    fn post(&self, path: &str, body: &[u8], _: Duration) -> NodeAnswer {
        let body = serde_json::from_slice(body).unwrap();
        self.asked.lock().unwrap().push((path.to_owned(), body));
        let (status, answer) = self.answer.clone().ok_or("no answer")?;
        Ok((status, answer.to_string().into_bytes()))
    }
}

/// `route`'s answer to `body` with a node that answers `answer`, and what the node was asked.
fn ask(
    route: &str,
    body: &str,
    answer: Option<(u16, Value)>,
) -> (u16, Value, Vec<(String, Value)>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let node = Arc::new(FakeNode {
        answer,
        asked: Mutex::new(Vec::new()),
    });
    let app = router(Arc::new(ApiState {
        store: Arc::new(store),
        network: NetworkDefinition::mainnet(),
        max_lag: None,
        now_ms: || 0,
        node_tip: None,
        node: Some(Arc::clone(&node) as Arc<dyn CoreApi>),
        genesis_end: std::sync::OnceLock::new(),
    }));
    let request = axum::http::Request::post(route)
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(body.to_owned()))
        .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (status, bytes) = runtime.block_on(async move {
        let answer = tower::ServiceExt::oneshot(app, request).await.unwrap();
        let status = answer.status().as_u16();
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
        (status, bytes.unwrap())
    });
    let asked = node.asked.lock().unwrap().clone();
    (status, serde_json::from_slice(&bytes).unwrap(), asked)
}

/// What the mainnet Gateway answered to each (recorded 2026-12-25); none reaches the node.
#[test]
fn a_bad_request_is_refused_as_the_mainnet_gateway_does() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("previews_refused.json")).unwrap();
    assert!(cases.len() > 15);
    for case in cases {
        let text = |name: &str| case[name].as_str().unwrap().to_owned();
        let (status, body, asked) = ask(&text("route"), &text("body"), None);
        assert_eq!(status, 400, "{case} {body}");
        assert_eq!(body["message"], case["message"], "{case}");
        let errors: Vec<Value> = body["details"]["validation_errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| json!([e["path"], e["errors"]]))
            .collect();
        assert_eq!(json!(errors), case["errors"], "{}", case["case"]);
        assert_eq!(asked, []);
    }
}

const PREVIEW: &str = r#"{"manifest":"DROP_ALL_PROOFS;","start_epoch_inclusive":5,"nonce":7,
    "signer_public_keys":[{"key_type":"EddsaEd25519","key_hex":"00"}],"blobs_hex":["ab"],
    "notary_public_key":{"key_type":"EcdsaSecp256k1","key_hex":"01"},"message":{"type":"Plaintext"},
    "flags":{"use_free_credit":true},"opt_ins":{"radix_engine_toolkit_receipt":true}}"#;

#[test]
fn the_node_is_asked_for_what_the_request_says_with_nothing_left_out() {
    let said = json!({
        "at_ledger_state": {"state_version": 9}, "encoded_receipt": "", "logs": [],
        "receipt": {"status": "Succeeded"}, "instruction_resource_changes": [{"index": 0}],
        "radix_engine_toolkit_receipt": {"kind": "CommitSuccess"},
    });
    let (status, body, asked) = ask("/transaction/preview", PREVIEW, Some((200, said)));
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({
            "encoded_receipt": "", "logs": [], "receipt": {"status": "Succeeded"},
            "resource_changes": [{"index": 0}],
            "radix_engine_toolkit_receipt": {"kind": "CommitSuccess"},
        })
    );
    let want = json!({
        "network": "mainnet", "manifest": "DROP_ALL_PROOFS;", "blobs_hex": ["ab"],
        "start_epoch_inclusive": 5, "end_epoch_exclusive": 0, "tip_percentage": 0, "nonce": 7,
        "notary_is_signatory": false, "message": {"type": "Plaintext"},
        "notary_public_key": {"key_type": "EcdsaSecp256k1", "key_hex": "01"},
        "signer_public_keys": [{"key_type": "EddsaEd25519", "key_hex": "00"}],
        "flags": {"use_free_credit": true, "assume_all_signature_proofs": false,
                  "skip_epoch_check": false, "disable_auth_checks": false},
        "options": {"radix_engine_toolkit_receipt": true},
    });
    assert_eq!(asked, [("/core/transaction/preview".to_owned(), want)]);
}

/// As the mainnet Gateway does (2026-12-25: it ran the preview).
#[test]
fn a_message_that_is_no_object_is_left_out() {
    for message in [r#""x""#, "[1,null]", "5", "null"] {
        let request = format!(
            r#"{{"manifest":"x","nonce":1,"signer_public_keys":[],"flags":{{}},"message":{message}}}"#
        );
        let (status, body, asked) = ask("/transaction/preview", &request, Some((200, json!({}))));
        assert_eq!((status, body), (200, json!({})), "{message}");
        assert_eq!(asked[0].1.get("message"), None, "{message}");
    }
}

/// Nor does a `null` the node gave, or a member not asked for, pass to the answer.
#[test]
fn a_v2_preview_answers_with_the_version_it_ran_at() {
    let request = r#"{"preview_transaction":{"type":"Compiled","preview_transaction_hex":"4d"},
        "flags":{"skip_epoch_check":true},"opt_ins":{"logs":true}}"#;
    let said = json!({"at_ledger_state": {"state_version": 9, "epoch": 1}, "receipt": null,
                      "logs": [{"level": "INFO", "message": "hi"}]});
    let (status, body, asked) = ask("/transaction/preview-v2", request, Some((200, said)));
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"at_ledger_state_version": 9, "logs": [{"level": "INFO", "message": "hi"}]})
    );
    let want = json!({
        "network": "mainnet",
        "preview_transaction": {"type": "Compiled", "preview_transaction_hex": "4d"},
        "flags": {"use_free_credit": false, "assume_all_signature_proofs": false,
                  "skip_epoch_check": true, "disable_auth_checks": false},
        "options": {"core_api_receipt": false, "radix_engine_toolkit_receipt": false, "logs": true},
    });
    assert_eq!(asked, [("/core/transaction/preview-v2".to_owned(), want)]);
}

/// A node of another version may not say it.
#[test]
fn a_v2_preview_without_a_version_says_the_rest() {
    let request =
        r#"{"preview_transaction":{"type":"Compiled","preview_transaction_hex":"4d"},"flags":{}}"#;
    let said = json!({"receipt": {"status": "Succeeded"}});
    let (status, body, _) = ask(
        "/transaction/preview-v2",
        request,
        Some((200, said.clone())),
    );
    assert_eq!((status, body), (200, said));
}

#[test]
fn what_the_node_refuses_is_the_client_s_error_and_its_silence_is_not() {
    let refused = json!({"error_type": "Basic", "code": 400, "message": "Invalid manifest"});
    let (status, body, _) = ask("/transaction/preview", PREVIEW, Some((400, refused)));
    assert_eq!(status, 400);
    assert_eq!(body["message"], "One or more errors occurred");
    let errors = json!([{"path": "?", "errors": ["Invalid manifest"]}]);
    assert_eq!(body["details"]["validation_errors"], errors);
    for silence in [
        None,
        Some((500, json!({"message": "x"}))),
        Some((400, json!({"no": "message"}))),
        Some((200, json!("not an object"))),
    ] {
        let (status, body, _) = ask("/transaction/preview", PREVIEW, silence.clone());
        assert_eq!(status, 500, "{silence:?}");
        assert_eq!(body["details"]["type"], "InternalServerError");
    }
}

/// The Gateway fails with a 500 on these two; radixd says what is wrong.
#[test]
fn a_type_given_as_a_number_is_refused_by_name() {
    let key = r#"{"manifest":"x","nonce":1,"signer_public_keys":[{"key_type":1,"key_hex":"00"}],"flags":{}}"#;
    let transaction =
        r#"{"preview_transaction":{"type":1,"preview_transaction_hex":"4d"},"flags":{}}"#;
    for (route, body, path) in [
        ("/transaction/preview", key, "SignerPublicKeys[0].KeyType"),
        (
            "/transaction/preview-v2",
            transaction,
            "PreviewTransaction.Type",
        ),
    ] {
        let (status, body, asked) = ask(route, body, None);
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["details"]["validation_errors"][0]["path"], path);
        assert_eq!(asked, []);
    }
}

/// Ends the short previews at once, and the long ones when it is let.
#[derive(Debug, Default)]
struct SlowNode {
    /// How many long ones it runs, and whether they may end.
    long: Mutex<(usize, bool)>,
    changed: std::sync::Condvar,
}

impl CoreApi for SlowNode {
    fn post(&self, _: &str, body: &[u8], _: Duration) -> NodeAnswer {
        if body.len() > 8 << 10 {
            let mut long = self.long.lock().unwrap();
            long.0 += 1;
            self.changed.notify_all();
            drop(self.changed.wait_while(long, |(_, may_end)| !*may_end));
        }
        Ok((200, b"{}".to_vec()))
    }
}

/// However many ask for long previews, one that is not long finds a turn: none has to end first.
#[tokio::test(flavor = "multi_thread")]
async fn a_short_preview_waits_for_no_long_one_to_end() {
    let node = Arc::new(SlowNode::default());
    let dir = tempfile::tempdir().unwrap();
    let app = router(Arc::new(ApiState {
        store: Arc::new(Store::open(dir.path(), false).unwrap()),
        network: NetworkDefinition::mainnet(),
        max_lag: None,
        now_ms: || 0,
        node_tip: None,
        node: Some(Arc::clone(&node) as Arc<dyn CoreApi>),
        genesis_end: std::sync::OnceLock::new(),
    }));
    let preview = |manifest: String| {
        let body = json!({"manifest": manifest, "nonce": 1, "signer_public_keys": [], "flags": {}});
        let request = axum::http::Request::post("/transaction/preview")
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        let answer = tower::ServiceExt::oneshot(app.clone(), request);
        async move { answer.await.unwrap().status().as_u16() }
    };
    let mut long = tokio::task::JoinSet::new();
    for _ in 0..8 {
        long.spawn(preview("DROP_ALL_PROOFS;".repeat(600)));
    }
    let running = Arc::clone(&node);
    let running = tokio::task::spawn_blocking(move || {
        let at_first = running.long.lock().unwrap();
        let most = Duration::from_secs(60);
        let three = running
            .changed
            .wait_timeout_while(at_first, most, |(n, _)| *n < 3);
        three.unwrap().0.0
    });
    assert_eq!(running.await.unwrap(), 3);
    // All eight have asked by now; those that wait would have a turn if there were one for them.
    let short = tokio::time::timeout(Duration::from_secs(4), preview("DROP_ALL_PROOFS;".into()));
    assert_eq!(short.await.unwrap(), 200);
    assert_eq!(node.long.lock().unwrap().0, 3);
    node.long.lock().unwrap().1 = true;
    node.changed.notify_all();
    while let Some(status) = long.join_next().await {
        assert_eq!(status.unwrap(), 200);
    }
    assert_eq!(node.long.lock().unwrap().0, 8);
}
