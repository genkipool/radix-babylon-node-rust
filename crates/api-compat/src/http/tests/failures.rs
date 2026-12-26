//! What a request answers when the index, a read of it or the node fails.

use std::time::Duration;

use super::committed_details::LATE;
use super::submit::{Api, Asked, EPOCH};
use super::*;
use crate::http::node_stream::{Untold, ask};
use crate::http::reads::read;
use crate::http::reads::{Answer, blocking};
use crate::http::{CoreApi, NodeAnswer};

fn state(dir: &std::path::Path) -> Arc<ApiState> {
    Arc::new(ApiState {
        store: Arc::new(index(dir).0),
        network: NetworkDefinition::stokenet(),
        max_lag: None,
        now_ms: || 0,
        node_tip: None,
        node: None,
        genesis_end: std::sync::OnceLock::new(),
    })
}

#[tokio::test]
async fn a_read_that_panics_is_an_error_and_not_a_connection_cut() {
    let dir = tempfile::tempdir().unwrap();
    let api = state(dir.path());
    let page = blocking(Arc::clone(&api), |_| -> Answer { panic!("a page") }).await;
    assert_eq!(page.unwrap_err().status(), 500);
    let part = read(&api, |_| -> Result<(), _> { panic!("a part") }).await;
    assert_eq!(part.unwrap_err().status(), 500);
}

/// How far behind the index is cannot be told from a round that does not read.
#[test]
fn a_lag_that_cannot_be_told_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    let mut batch = Batch::new(51, 51);
    batch.put(Table::Round, 51u64.to_be_bytes().to_vec(), vec![1]);
    store.commit(&batch).unwrap();
    let max_lag = Some(Duration::from_secs(1));
    with_server_at(
        store,
        max_lag,
        || ROUND_MS,
        None,
        move |base| {
            let (status, body) = post(base, &json!({"address": address}));
            assert_eq!(status, 500, "{body}");
            let why = body["message"].as_str().unwrap();
            assert!(why.ends_with("the ledger state does not read"), "{why}");
            // A route that asks only how far behind the index is.
            let (status, body) = post_to(base, "/transaction/construction", &json!({}));
            assert_eq!(status, 500, "{body}");
            let why = body["message"].as_str().unwrap();
            assert!(why.ends_with("the ledger state does not read"), "{why}");
        },
    );
}

/// An index that has followed no round yet cannot tell what a time names.
#[test]
fn a_time_before_any_round_is_followed_is_not_synced_up() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.commit(&Batch::new(1, 50)).unwrap();
    with_server(store, |base| {
        let enc = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::stokenet());
        let account = node(EntityType::GlobalAccount, 1);
        let account = enc.encode(account.as_bytes()).unwrap();
        let at = json!({"timestamp": "2026-01-01T00:00:00Z"});
        let request = json!({"address": account, "at_ledger_state": at});
        let (status, body) = post(base, &request);
        assert_eq!(status, 503, "{body}");
        assert_eq!(body["details"]["type"], "NotSyncedUpError", "{body}");
    });
}

#[test]
fn only_a_resource_has_holders() {
    let dir = tempfile::tempdir().unwrap();
    let (store, account) = index(dir.path());
    let mut batch = Batch::new(51, 51);
    let known = radixd_index_store::HOLDERS_KNOWN.to_vec();
    batch.put(Table::Checkpoint, known, Vec::new());
    store.commit(&batch).unwrap();
    with_server(store, move |base| {
        let request = json!({"resource_address": account});
        let (status, body) = post_to(base, "/extensions/resource-holders/page", &request);
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["details"]["type"], "InvalidEntityError", "{body}");
    });
}

/// The rounds before the index's first are the node's to tell: one that does not answer, or
/// whose answer is not a list, is an error and not a page from another place.
#[tokio::test]
async fn an_old_start_a_node_does_not_tell_is_an_error() {
    let validator = "validator_rdx1sd5368vqdmjk0y2w7ymdts02cz9c52858gpyny56xdvzuheepdeyy0";
    let epoch = json!({"epoch": 1, "round": 1});
    let version = json!({"state_version": 5});
    for (route, request) in [
        ("/stream/transactions", json!({"from_ledger_state": epoch})),
        (
            "/statistics/validators/uptime",
            json!({"validator_addresses": [validator], "from_ledger_state": version}),
        ),
    ] {
        for node in [None, Some((200, json!({"transactions": 5})))] {
            let nodes = vec![node; 4];
            let api = Api::over(&[], (LATE, EPOCH), NetworkDefinition::mainnet(), &nodes);
            let (status, body) = api.post(route, request.to_string()).await;
            assert_eq!(status, 500, "{route}: {body}");
            let why = body["message"].as_str().unwrap();
            let want = "the node did not give the transaction";
            assert!(why.ends_with(want), "{route}: {why}");
        }
    }
}

/// A node that answers everything alike.
#[derive(Debug)]
struct Says(NodeAnswer);

impl CoreApi for Says {
    fn post(&self, _: &str, _: &[u8], _: Duration) -> NodeAnswer {
        self.0.clone()
    }
}

/// The operator is told what went wrong with the node: whether it answered, and what.
#[tokio::test]
async fn why_the_node_told_nothing_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut api = Arc::into_inner(state(dir.path())).unwrap();
    let body = |text: &str| text.as_bytes().to_vec();
    for (answer, want) in [
        (Err("Connection refused".into()), "Connection refused"),
        (
            Ok((500, body(r#"{"message":"out of memory"}"#))),
            "it answered with status 500: out of memory",
        ),
        (Ok((410, body("gone"))), "it answered with status 410"),
        (
            Ok((200, body("<html>"))),
            "its answer does not read: expected value at line 1 column 1",
        ),
    ] {
        api.node = Some(Arc::new(Says(answer)));
        let told: Result<Value, Untold> = ask(&api, "/core/x", json!({})).await;
        assert_eq!(told, Err(Untold::Unusable(want.into())));
    }
    api.node = None;
    let told: Result<Value, Untold> = ask(&api, "/core/x", json!({})).await;
    assert_eq!(
        told,
        Err(Untold::Unusable("there is no node to ask".into()))
    );
}

/// A node with no transactions that says `status` of its network.
#[derive(Debug)]
struct OddGenesis {
    status: Value,
    asked: tokio::sync::mpsc::UnboundedSender<Asked>,
}

impl CoreApi for OddGenesis {
    fn post(&self, path: &str, body: &[u8], within: Duration) -> NodeAnswer {
        if path == "/core/status/network-status" {
            return Ok((200, self.status.to_string().into_bytes()));
        }
        let body = serde_json::from_slice(body).unwrap();
        let _ = self.asked.send((path.to_owned(), body, within));
        Ok((200, br#"{"transactions":[]}"#.to_vec()))
    }
}

/// An end of the genesis that does not read is not taken for a pruned genesis; nor is a genesis
/// taken for pruned while the node answers for it.
#[tokio::test]
async fn where_the_genesis_ends_is_never_guessed() {
    let unread = json!({"post_genesis_state_identifier": {"state_version": "x"}});
    for (status, looked) in [(unread, 0), (json!({}), 1)] {
        let network = NetworkDefinition::mainnet();
        let mut api = Api::with_node(&[], (LATE, EPOCH), network, |asked| {
            Arc::new(OddGenesis { status, asked })
        });
        let request = json!({"from_ledger_state": {"epoch": 1, "round": 1}});
        let (code, answer) = api.post("/stream/transactions", request.to_string()).await;
        assert_eq!(code, 500, "{answer}");
        let asked = std::iter::from_fn(|| api.asked.try_recv().ok()).count();
        assert_eq!(asked, looked);
    }
}
