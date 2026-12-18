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
    genesis_index_with(dir, true)
}

/// [`genesis_index`], without supply totals when `supply` is false (as an index seeded past
/// genesis, or made before them: entity details then read the resource's own state).
fn genesis_index_with(dir: &std::path::Path, supply: bool) -> Store {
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
    let mut batch =
        radixd_indexer::stretch_batch(&receipts, &mut Ancestry::default(), &store).unwrap();
    if !supply {
        batch.delete(
            radixd_index_store::Table::Checkpoint,
            radixd_index_store::SUPPLY_FROM_GENESIS.to_vec(),
        );
    }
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

/// `/state/entity/details` at the end of genesis for a sample of what genesis creates (the
/// faucet and genesis helper, the consensus manager, the transaction tracker, packages,
/// resources, validators and accounts), every opt-in on, at both aggregation levels, as the
/// mainnet Gateway answered (`entity-details-genesis.jsonl.zst`, `details_genesis_probe.py`).
#[test]
fn genesis_entity_details_answer_as_the_mainnet_gateway() {
    genesis_details_differences(true, 208);
}

/// Without totals from genesis the supply comes from the resource's own state, as before
/// `resource_supply`: `total_minted`/`total_burned` of fungibles are then missing, and the
/// others still answer the same.
#[test]
fn genesis_entity_details_without_supply_rows_read_the_resources_state() {
    genesis_details_differences(false, 232);
}

fn genesis_details_differences(supply: bool, expected: usize) {
    let recorded = radixd_testdata::read(
        radixd_testdata::mainnet_dir().join("../gateway-mainnet/entity-details-genesis.jsonl.zst"),
    )
    .unwrap();
    let cases: Vec<Value> = String::from_utf8(recorded)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let store = genesis_index_with(dir.path(), supply);
    let (sender, seen) = std::sync::mpsc::channel();
    with_mainnet_server(store, move |base| {
        let (mut items, mut differences) = (0, Vec::new());
        for case in &cases {
            let (status, mut got) = post_to(base, "/state/entity/details", &case["request"]);
            let mut want = case["answer"].clone();
            assert_eq!(u64::from(status), case["status"].as_u64().unwrap());
            for body in [&mut got, &mut want] {
                if let Some(o) = body.as_object_mut() {
                    o.remove("trace_id");
                    o.remove("ledger_state");
                }
            }
            let (got, want) = (&got["items"], &want["items"]);
            for (ours, theirs) in got.as_array().unwrap().iter().zip(want.as_array().unwrap()) {
                let level = case["request"]["aggregation_level"].as_str().unwrap();
                let at = format!("{level} {}", theirs["address"].as_str().unwrap());
                json_differences(&at, ours, theirs, &mut differences);
                items += 1;
            }
            assert_eq!(
                got.as_array().unwrap().len(),
                want.as_array().unwrap().len()
            );
        }
        sender.send((cases.len(), items, differences)).unwrap();
    });
    let (cases, items, differences) = seen.recv().unwrap();
    assert_eq!((cases, items), (12, 182));
    // Not served yet (listed in the F2 log as pending): packages' code, schemas and blueprints,
    // resources' native details, the consensus manager's and transaction
    // tracker's details. Pinned by field and count: anything else, or more of these, fails;
    // serving one of them means removing it here.
    let pending = |d: &&String| {
        let field = d.split(": ").next().unwrap();
        let field = &field[field.find('.').unwrap()..];
        [
            ".details.vm_type",
            ".details.schemas",
            ".details.codes",
            ".details.code_hex",
            ".details.code_hash_hex",
            ".details.blueprints",
            ".details.native_resource_details",
        ]
        .contains(&field)
            || (!supply
                && [
                    ".details.total_supply",
                    ".details.total_minted",
                    ".details.total_burned",
                ]
                .contains(&field))
            || (field == ".details"
                && (d.contains(" consensusmanager_rdx1") || d.contains(" transactiontracker_rdx1")))
    };
    let other: Vec<&String> = differences.iter().filter(|d| !pending(d)).collect();
    assert_eq!(other, Vec::<&String>::new());
    assert_eq!(differences.len(), expected);
}

/// Where two JSON values differ, one line per path (an object's keys in either, an array's
/// items by index).
fn json_differences(path: &str, ours: &Value, theirs: &Value, out: &mut Vec<String>) {
    match (ours, theirs) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for k in keys {
                let (x, y) = (a.get(k), b.get(k));
                match (x, y) {
                    (Some(x), Some(y)) => json_differences(&format!("{path}.{k}"), x, y, out),
                    _ => out.push(format!("{path}.{k}: ours {x:?}, gateway {y:?}")),
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                json_differences(&format!("{path}[{i}]"), x, y, out);
            }
        }
        _ if ours != theirs => out.push(format!("{path}: ours {ours}, gateway {theirs}")),
        _ => {}
    }
}

/// `ResolveHeavyPageSize`: 10 when `limit_per_page` is absent or null, else what is asked up
/// to 20 (genesis has no package with more than 10 blueprints to show it on a page).
#[test]
fn a_heavy_page_holds_ten_by_default_and_at_most_twenty() {
    use serde_json::json;
    for (asked, holds) in [
        (json!({}), 10),
        (json!({"limit_per_page": null}), 10),
        (json!({"limit_per_page": 3}), 3),
        (json!({"limit_per_page": 20}), 20),
        (json!({"limit_per_page": 21}), 20),
        (json!({"limit_per_page": 500}), 20),
    ] {
        assert_eq!(super::heavy_limit(&asked), holds, "{asked}");
    }
}
