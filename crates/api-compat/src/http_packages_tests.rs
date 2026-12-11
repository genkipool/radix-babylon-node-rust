#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

use std::sync::Arc;

use radix_common::crypto::Hash;
use radix_common::network::NetworkDefinition;
use radixd_index_store::Store;
use radixd_ingest::Ancestry;
use radixd_ledger_types::{LedgerHashes, RoundInfo};
use serde_json::Value;

use super::super::{ApiState, router};

/// The corpus' first page from genesis (versions 1 to 9, where the native packages are
/// published), indexed.
fn genesis_index(dir: &std::path::Path) -> Store {
    let store = Store::open(dir, false).unwrap();
    // Before genesis: the round the ledger state reads (the pages index no round update).
    let roots = LedgerHashes {
        state_root: Hash([0; 32]),
        transaction_root: Hash([0; 32]),
        receipt_root: Hash([0; 32]),
    };
    let round = RoundInfo {
        epoch: 32_717,
        round: 0,
        proposer_timestamp_ms: 0,
    };
    store
        .commit(&radixd_indexer::seed_end(0, 0, &roots, (0, &round)).unwrap())
        .unwrap();
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let page = radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30).unwrap();
    let receipts: Vec<_> = page
        .transactions
        .iter()
        .map(|t| {
            (
                t.state_version,
                radixd_ledger_types::decode_receipt(&t.receipt).unwrap(),
            )
        })
        .collect();
    let batch =
        radixd_indexer::stretch_batch(&receipts, &mut Ancestry::default(), Some(&store)).unwrap();
    store.commit(&batch).unwrap();
    store
}

fn with_mainnet_server(store: Store, client: impl FnOnce(&str) + Send + 'static) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = router(Arc::new(ApiState {
            store: Arc::new(store),
            network: NetworkDefinition::mainnet(),
            max_lag: None,
            now_ms: || 0,
            node_tip: None,
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        tokio::task::spawn_blocking(move || client(&base))
            .await
            .unwrap();
        server.abort();
    });
}

fn post(base: &str, body: &Value) -> (u16, Value) {
    post_to(base, "/state/package/page/blueprints", body)
}

fn post_to(base: &str, route: &str, body: &Value) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .post(&format!("{base}{route}"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .unwrap();
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap();
    (status, serde_json::from_str(&text).unwrap())
}

/// The mainnet Gateway's answers at version 9 for every package genesis publishes, and pages
/// of the resource package (`testdata/gateway-mainnet/package-blueprints.jsonl.zst`): the
/// same status, and the same body but the ledger state (its round and timestamp come from the
/// consensus, which this page does not index).
#[test]
fn genesis_packages_answer_as_the_mainnet_gateway() {
    assert_eq!(
        recorded_answers_match("package-blueprints", "blueprints"),
        (20, 15 + 9 + 10 + 10)
    );
}

/// The same for their code (`package-codes.jsonl.zst`): each genesis package's one code (13
/// native, the faucet's and genesis helper's Scrypto), and pages of the resource package's.
#[test]
fn genesis_package_codes_answer_as_the_mainnet_gateway() {
    assert_eq!(
        recorded_answers_match("package-codes", "codes"),
        (18, 15 + 1 + 1)
    );
}

/// Asks every recorded request of `testdata/gateway-mainnet/<file>.jsonl.zst` of
/// `/state/package/page/<route>` and checks the answer; gives the cases and items seen.
fn recorded_answers_match(file: &str, route: &'static str) -> (usize, usize) {
    let recorded = radixd_testdata::read(
        radixd_testdata::mainnet_dir().join(format!("../gateway-mainnet/{file}.jsonl.zst")),
    )
    .unwrap();
    let cases: Vec<Value> = String::from_utf8(recorded)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let store = genesis_index(dir.path());
    let (sender, seen) = std::sync::mpsc::channel();
    with_mainnet_server(store, move |base| {
        let mut items = 0;
        let route = format!("/state/package/page/{route}");
        for case in &cases {
            let (status, mut got) = post_to(base, &route, &case["request"]);
            let mut want = case["answer"].clone();
            assert_eq!(
                status,
                case["status"].as_u64().unwrap() as u16,
                "{}",
                case["request"]
            );
            for body in [&mut got, &mut want] {
                if let Some(o) = body.as_object_mut() {
                    o.remove("trace_id");
                    o.remove("traceId");
                    if let Some(state) = o.remove("ledger_state") {
                        assert_eq!(state["state_version"], 9);
                    }
                }
            }
            items += want["items"].as_array().map_or(0, Vec::len);
            assert_eq!(got, want, "{}", case["request"]);
        }
        sender.send((cases.len(), items)).unwrap();
    });
    seen.recv().unwrap()
}

/// An earlier version the index holds no ledger state for: "Entity not found" (as the mainnet
/// Gateway answers) when the package was created after it, the refusal otherwise (a package
/// that already existed, a version not reached yet).
#[test]
fn before_a_package_exists_answers_entity_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let store = genesis_index(dir.path());
    // As a seeded index: rounds (so ledger states) known only from its last version on.
    let round = RoundInfo {
        epoch: 32_717,
        round: 0,
        proposer_timestamp_ms: 0,
    };
    let roots = LedgerHashes {
        state_root: Hash([0; 32]),
        transaction_root: Hash([0; 32]),
        receipt_root: Hash([0; 32]),
    };
    let mut batch = radixd_indexer::seed_end(10, 0, &roots, (10, &round)).unwrap();
    batch.delete(
        radixd_index_store::Table::Round,
        0u64.to_be_bytes().to_vec(),
    );
    store.commit(&batch).unwrap();
    // The genesis packages and the versions that created them, latest first.
    let enc = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let mut created: Vec<(u64, String)> = store
        .scan_prefix(radixd_index_store::Table::GlobalEntity, &[])
        .unwrap()
        .into_iter()
        .filter(|(key, _)| key.first() == Some(&0x0d))
        .map(|(key, value)| {
            (
                u64::from_be_bytes(value.as_slice().try_into().unwrap()),
                enc.encode(&key).unwrap(),
            )
        })
        .collect();
    created.sort();
    let (latest_at, latest) = created.last().cloned().unwrap();
    let (first_at, first) = created.first().cloned().unwrap();
    assert!(first_at < latest_at, "{created:?}");
    assert!(latest_at > 1);
    with_mainnet_server(store, move |base| {
        let ask = |package: &str, at: u64| {
            post(
                base,
                &serde_json::json!({
                    "package_address": package,
                    "at_ledger_state": {"state_version": at}
                }),
            )
        };
        let (status, body) = ask(&latest, latest_at - 1);
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["details"]["type"], "EntityNotFoundError");
        assert_eq!(body["details"]["address"], latest.as_str());
        // Existed then: the version still cannot be read here.
        let (status, body) = ask(&first, latest_at - 1);
        assert_ne!(status, 404, "{body}");
        // Not reached yet: refused whether or not the package exists.
        let (status, body) = ask(&latest, 1_000);
        assert_eq!(status, 400, "{body}");
        let mut never = [7u8; 30];
        never[0] = 0x0d;
        let unknown = enc.encode(&never).unwrap();
        let (status, body) = ask(&unknown, 1);
        assert_eq!(status, 404, "{body}");
        let (status, body) = ask(&unknown, 1_000);
        assert_eq!(status, 400, "{body}");
    });
}

#[path = "http_created_tests.rs"]
mod created;
