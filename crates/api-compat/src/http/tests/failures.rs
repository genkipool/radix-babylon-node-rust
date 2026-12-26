//! What a request answers when the index, a read of it or the node fails.

use std::time::Duration;

use super::committed_details::LATE;
use super::submit::{Api, EPOCH};
use super::*;
use crate::http::reads::{Answer, blocking};
use crate::http::tx_details::read;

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
