//! `/transaction/submit`, against a node that answers what a test says.

use std::sync::Mutex;
use std::time::Duration;

use radix_common::crypto::Ed25519PrivateKey;
use radix_common::types::Epoch;
use radix_transactions::builder::{ManifestBuilder, TransactionBuilder};
use radix_transactions::model::{
    NotarizedTransactionV1, TransactionHeaderV1, TransactionPayload as _,
};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::*;
use crate::http::{CoreApi, NodeAnswer};

/// A request to the node: its path, its body and how long its answer is waited for.
pub(super) type Asked = (String, Value, Duration);

/// What a node whose genesis is one transaction says of its network. The API asks it once for
/// all requests, so the nodes of these tests do not tell of it.
pub(super) fn one_genesis_transaction() -> NodeAnswer {
    let status = json!({"post_genesis_state_identifier": {"state_version": 1}});
    Ok((200, status.to_string().into_bytes()))
}

/// What it says when it has pruned its genesis: not where that ends.
pub(super) fn pruned_genesis() -> NodeAnswer {
    let status = json!({"current_state_identifier": {"state_version": 1_000_000}});
    Ok((200, status.to_string().into_bytes()))
}

/// Gives the answers in order, the last one for good, and tells of each request.
#[derive(Debug)]
struct FakeNode {
    answers: Mutex<Vec<Option<(u16, Value)>>>,
    asked: mpsc::UnboundedSender<Asked>,
}

impl CoreApi for FakeNode {
    fn post(&self, path: &str, body: &[u8], within: Duration) -> NodeAnswer {
        if path == "/core/status/network-status" {
            let answers = self.answers.lock().unwrap();
            let prunes = answers.iter().flatten().any(|(status, _)| *status == 410);
            return if prunes {
                pruned_genesis()
            } else {
                one_genesis_transaction()
            };
        }
        let body = serde_json::from_slice(body).unwrap();
        let _ = self.asked.send((path.to_owned(), body, within));
        let mut answers = self.answers.lock().unwrap();
        let answer = match answers.len() {
            1 => answers[0].clone(),
            _ => answers.remove(0),
        };
        let (status, body) = answer.ok_or("no answer")?;
        Ok((status, body.to_string().into_bytes()))
    }
}

/// A row of the index.
pub(super) use crate::support_tests::TableRow;

pub(super) struct Api {
    app: axum::Router,
    pub(super) asked: mpsc::UnboundedReceiver<Asked>,
    _dir: tempfile::TempDir,
}

impl Api {
    /// On `network` in `epoch`, with a node that gives `answers`.
    pub(super) fn new(
        network: NetworkDefinition,
        epoch: u64,
        answers: &[Option<(u16, Value)>],
    ) -> Self {
        Self::at((47, epoch), network, answers)
    }

    /// The same with the index at `version`.
    pub(super) fn at(
        ledger: (u64, u64),
        network: NetworkDefinition,
        answers: &[Option<(u16, Value)>],
    ) -> Self {
        Self::over(&[], ledger, network, answers)
    }

    /// The same with `rows` in the index.
    pub(super) fn over(
        rows: &[TableRow],
        ledger: (u64, u64),
        network: NetworkDefinition,
        answers: &[Option<(u16, Value)>],
    ) -> Self {
        Self::with_node(rows, ledger, network, |asked| {
            Arc::new(FakeNode {
                answers: Mutex::new(answers.to_vec()),
                asked,
            })
        })
    }

    /// The same with the node `node` makes, which tells what it is asked.
    pub(super) fn with_node(
        rows: &[TableRow],
        (version, epoch): (u64, u64),
        network: NetworkDefinition,
        node: impl FnOnce(mpsc::UnboundedSender<Asked>) -> Arc<dyn CoreApi>,
    ) -> Self {
        Self::with_or_without((rows, version, epoch), network, |asked| Some(node(asked)))
    }

    fn with_or_without(
        (rows, version, epoch): (&[TableRow], u64, u64),
        network: NetworkDefinition,
        node: impl FnOnce(mpsc::UnboundedSender<Asked>) -> Option<Arc<dyn CoreApi>>,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let roots = LedgerHashes {
            state_root: Hash([1; 32]),
            transaction_root: Hash([2; 32]),
            receipt_root: Hash([3; 32]),
        };
        let round = RoundInfo {
            epoch,
            round: 4,
            proposer_timestamp_ms: ROUND_MS,
        };
        let mut end = seed_end(version, version - 2, &roots, (version, &round)).unwrap();
        for (table, key, value) in rows {
            end.put(*table, key.clone(), value.clone());
        }
        store.commit(&end).unwrap();
        let (tell, asked) = mpsc::unbounded_channel();
        let app = router(Arc::new(ApiState {
            store: Arc::new(store),
            network,
            max_lag: None,
            now_ms: || 0,
            node_tip: None,
            node: node(tell),
            genesis_end: std::sync::OnceLock::new(),
        }));
        Self {
            app,
            asked,
            _dir: dir,
        }
    }

    pub(super) async fn submit(&self, hex: &str) -> (u16, Value) {
        let body = json!({"notarized_transaction_hex": hex}).to_string();
        self.post("/transaction/submit", body).await
    }

    pub(super) async fn post(&self, route: &str, body: String) -> (u16, Value) {
        let (status, _, answer) = self.post_for_headers(route, body).await;
        (status, answer)
    }

    pub(super) async fn post_for_headers(
        &self,
        route: &str,
        body: String,
    ) -> (u16, axum::http::HeaderMap, Value) {
        let request = axum::http::Request::post(route)
            .body(axum::body::Body::from(body))
            .unwrap();
        let answer = tower::ServiceExt::oneshot(self.app.clone(), request)
            .await
            .unwrap();
        let status = answer.status().as_u16();
        let headers = answer.headers().clone();
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, headers, serde_json::from_slice(&bytes).unwrap())
    }
}

pub(super) const EPOCH: u64 = 1000;

/// A transaction Stokenet would take in the epochs from `start` to before `end`.
fn transaction(start: u64, end: u64) -> String {
    hex::encode(
        notarized(&NetworkDefinition::stokenet(), start, end)
            .to_raw()
            .unwrap(),
    )
}

pub(super) fn notarized(
    network: &NetworkDefinition,
    start: u64,
    end: u64,
) -> NotarizedTransactionV1 {
    let key = Ed25519PrivateKey::from_u64(7).unwrap();
    TransactionBuilder::new()
        .header(TransactionHeaderV1 {
            network_id: network.id,
            start_epoch_inclusive: Epoch::of(start),
            end_epoch_exclusive: Epoch::of(end),
            nonce: 1,
            notary_public_key: key.public_key().into(),
            notary_is_signatory: true,
            tip_percentage: 0,
        })
        .manifest(ManifestBuilder::new().drop_all_proofs().build())
        .notarize(&key)
        .build()
}

pub(super) fn accepted() -> Option<(u16, Value)> {
    Some((200, json!({"duplicate": false})))
}

pub(super) fn refused(permanent: bool) -> Option<(u16, Value)> {
    let details = json!({
        "type": "Rejected", "error_message": "no fee", "is_fresh": true,
        "is_payload_rejection_permanent": permanent, "is_intent_rejection_permanent": false,
    });
    Some((
        400,
        json!({"code": 400, "message": "m", "details": details}),
    ))
}

/// What the Gateways of mainnet and Stokenet answered to each (recorded 2026-12-25). The mainnet
/// one repeats the message as the `type`, against its own API's definition.
#[tokio::test]
async fn a_transaction_no_network_can_take_is_refused_in_the_gateways_words() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("submit_refused.json")).unwrap();
    assert!(cases.len() > 30);
    for case in cases {
        let network = match case["network"].as_str().unwrap() {
            "mainnet" => NetworkDefinition::mainnet(),
            _ => NetworkDefinition::stokenet(),
        };
        let mut api = Api::new(network, case["epoch"].as_u64().unwrap(), &[accepted()]);
        let (status, body) = api.submit(case["hex"].as_str().unwrap()).await;
        assert_eq!(status, 400, "{case}");
        assert_eq!(body["code"], 400);
        assert_eq!(body["message"], case["message"], "{}", case["case"]);
        assert_eq!(body["details"], json!({"type": "InvalidTransactionError"}));
        assert!(api.asked.try_recv().is_err(), "{case}");
    }
}

/// The mainnet Gateway's messages for bodies that hold no transaction (recorded 2026-12-25).
#[tokio::test]
async fn a_body_without_a_transaction_is_an_invalid_request() {
    let api = Api::new(NetworkDefinition::stokenet(), EPOCH, &[accepted()]);
    for (hex, errors) in [
        (
            "zz",
            json!(["'Notarized Transaction Hex' must be HEX-encoded value."]),
        ),
        (
            "",
            json!(["'Notarized Transaction Hex' must not be empty."]),
        ),
    ] {
        let (status, body) = api.submit(hex).await;
        assert_eq!(status, 400);
        let error = &body["details"]["validation_errors"][0];
        assert_eq!(error["path"], "NotarizedTransactionHex");
        assert_eq!(error["errors"], errors);
    }
}

#[tokio::test]
async fn it_is_taken_from_one_epoch_before_its_first_to_its_last() {
    for (start, end, taken) in [
        (EPOCH + 2, EPOCH + 5, false),
        (EPOCH + 1, EPOCH + 5, true),
        (EPOCH - 5, EPOCH + 1, true),
        (EPOCH - 5, EPOCH, false),
    ] {
        let api = Api::new(NetworkDefinition::stokenet(), EPOCH, &[accepted()]);
        let (status, _) = api.submit(&transaction(start, end)).await;
        assert_eq!(status == 200, taken, "{start} {end}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_node_is_given_it_at_once_and_again_while_it_is_not_committed() {
    let answers = [accepted(), None, refused(false), accepted()];
    let mut api = Api::new(NetworkDefinition::stokenet(), EPOCH, &answers);
    let hex = transaction(EPOCH, EPOCH + 5);
    let came = Instant::now();
    assert_eq!(api.submit(&hex).await, (200, json!({"duplicate": false})));
    assert_eq!(api.submit(&hex).await, (200, json!({"duplicate": true})));
    for wait in [0, 10, 30, 70, 150] {
        let (path, body, within) = api.asked.recv().await.unwrap();
        assert_eq!(came.elapsed().as_secs(), wait);
        assert_eq!(path, "/core/transaction/submit");
        assert_eq!(within, Duration::from_secs(4));
        assert_eq!(
            body,
            json!({"network": "stokenet", "notarized_transaction_hex": hex,
                   "force_recalculate": false})
        );
    }
    let more = tokio::time::timeout(Duration::from_secs(3600), api.asked.recv()).await;
    assert!(more.is_err());

    // Given up on, and sent again: the node is given it again.
    let came = Instant::now();
    assert_eq!(api.submit(&hex).await, (200, json!({"duplicate": false})));
    for wait in [0, 10, 30, 70, 150] {
        let (_, body, _) = api.asked.recv().await.unwrap();
        assert_eq!(came.elapsed().as_secs(), wait);
        assert_eq!(body["notarized_transaction_hex"], json!(hex));
    }
}

#[tokio::test(start_paused = true)]
async fn one_the_node_will_never_take_is_refused_then_and_after() {
    let mut api = Api::new(NetworkDefinition::stokenet(), EPOCH, &[refused(true)]);
    let hex = transaction(EPOCH, EPOCH + 5);
    for _ in 0..2 {
        let (status, body) = api.submit(&hex).await;
        assert_eq!((status, &body["message"]), (400, &json!("no fee")));
        assert_eq!(body["details"], json!({"type": "InvalidTransactionError"}));
    }
    assert!(api.asked.recv().await.is_some());
    let more = tokio::time::timeout(Duration::from_secs(3600), api.asked.recv()).await;
    assert!(more.is_err());
}

#[tokio::test(start_paused = true)]
async fn it_goes_on_when_the_client_leaves() {
    let mut api = Api::new(NetworkDefinition::stokenet(), EPOCH, &[None]);
    let hex = transaction(EPOCH, EPOCH + 5);
    tokio::select! {
        biased;
        // First, so that a slow thread cannot show the answer before the question.
        () = async { while api.asked.is_empty() { tokio::task::yield_now().await } } => {}
        _ = api.submit(&hex) => panic!("the client was to leave before the answer"),
    }
    for _ in 0..5 {
        assert!(api.asked.recv().await.is_some());
    }
}

/// An index the node has pruned past is emptied: a transaction still to be given to the node must
/// not hold it open until its epochs end.
#[tokio::test(start_paused = true)]
async fn one_still_being_given_does_not_hold_an_index_nobody_serves_from() {
    let mut api = Api::new(NetworkDefinition::stokenet(), EPOCH, &[accepted()]);
    api.submit(&transaction(EPOCH, EPOCH + 5)).await;
    assert!(api.asked.recv().await.is_some());
    api.app = axum::Router::new();
    // The node, which the API's state holds, is gone with it: its end of the channel is closed.
    assert!(api.asked.recv().await.is_none());
}

/// A node that fails is not one that refuses: the transaction is given to it again.
#[tokio::test(start_paused = true)]
async fn it_is_given_again_to_a_node_that_fails() {
    let failed = Some((500, json!({"message": "out of memory"})));
    let mut api = Api::new(NetworkDefinition::stokenet(), EPOCH, &[failed, accepted()]);
    let hex = transaction(EPOCH, EPOCH + 5);
    assert_eq!(api.submit(&hex).await, (200, json!({"duplicate": false})));
    for _ in 0..2 {
        assert!(api.asked.recv().await.is_some());
    }
}

/// An API with no node to give it to keeps it all the same, as when the node does not answer.
#[tokio::test(start_paused = true)]
async fn without_a_node_it_is_taken_and_kept() {
    let api = Api::with_or_without((&[], 47, EPOCH), NetworkDefinition::stokenet(), |_| None);
    let hex = transaction(EPOCH, EPOCH + 5);
    assert_eq!(api.submit(&hex).await, (200, json!({"duplicate": false})));
    assert_eq!(api.submit(&hex).await, (200, json!({"duplicate": true})));
}
