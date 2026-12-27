//! Fuzzing of every route, from its body to its answer: what anyone can send to a public node. The
//! router is the whole one, over an index with something of each kind and a node that has
//! mainnet's first 2,000 transactions. Whatever the body, the answer is one of the Gateway's,
//! never a failure of this program: a 500 here is a panic in a read, or something the index or
//! the node said that the route did not expect. Deterministic (fixed seed); `RADIXD_FUZZ_CASES`
//! raises the number of cases.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use radixd_index_store::{Marker, marker_key};
use radixd_testdata::fuzz::{CASES, Rng, cases};

use super::submit::{EPOCH, TableRow};
use super::tx_stream::old_rounds::first_ones_and;
use super::*;
use crate::support_tests::mutate;
use crate::validators::tests::{active_set, validator_rows};

mod requests;
mod transactions;

/// The last version of the index: the node has the transactions up to there.
const TOP: u64 = 2000;

/// Slower than this for one request is a bug, in a build that is not optimized: each time it is
/// asked, not once behind the pages of another test.
const SLOWEST: Duration = Duration::from_secs(5);

/// The file that says which routes there are.
const ROUTES: &str = include_str!("../../http.rs");

/// Every route of the router, as its source names them.
fn routes() -> Vec<&'static str> {
    let (_, after) = ROUTES.split_once("Router::new()").unwrap();
    let (all, _) = after.split_once(".with_state(").unwrap();
    all.split('"')
        .filter(|part| part.starts_with('/'))
        .collect()
}

/// What the corpus' first page of mainnet writes: the native packages and resources.
fn genesis() -> Vec<TableRow> {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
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
        .commit(&seed_end(0, 0, &roots, (0, &round)).unwrap())
        .unwrap();
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let page = radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30).unwrap();
    let receipts: Vec<_> = page
        .transactions
        .iter()
        .map(|t| {
            let receipt = radixd_ledger_types::decode_receipt(&t.receipt);
            (t.state_version, receipt.unwrap())
        })
        .collect();
    let mut seen = radixd_ingest::Ancestry::default();
    let batch = radixd_indexer::stretch_batch(&receipts, &mut seen, &store).unwrap();
    batch.puts().to_vec()
}

fn rows() -> Vec<TableRow> {
    let mut rows = genesis();
    rows.extend(requests::rows());
    rows.extend_from_slice(fixture::holdings().puts());
    rows.push(super::deposit_check::state(
        &node(EntityType::GlobalAccount, 1),
        0,
    ));
    rows.extend(validator_rows(1, 3, 0));
    rows.extend(validator_rows(2, 20, 0));
    rows.push(active_set(3, &[(1, 5.into())]));
    for version in [1039, 1040] {
        rows.push((
            Table::TxMarker,
            marker_key(Marker::User, version),
            Vec::new(),
        ));
    }
    rows
}

/// The JSON pointers to what is inside `value`, itself too.
fn places(value: &Value, at: &str, found: &mut Vec<String>) {
    found.push(at.to_owned());
    match value {
        Value::Object(members) => members
            .iter()
            .for_each(|(name, member)| places(member, &format!("{at}/{name}"), found)),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .for_each(|(i, item)| places(item, &format!("{at}/{i}"), found)),
        _ => {}
    }
}

/// `body` with one of the values in it, or itself, changed for one of `others`.
fn swapped(rng: &mut Rng, body: &mut Value, others: &[Value]) {
    let mut all = Vec::new();
    places(body, "", &mut all);
    if let Some(place) = body.pointer_mut(&all[rng.below(all.len())]) {
        *place = others[rng.below(others.len())].clone();
    }
}

/// What a value is changed for: odd ones, and those of every request.
fn others(requests: &BTreeMap<&str, Value>) -> Vec<Value> {
    let mut others = vec![
        json!(null),
        json!(true),
        json!(0),
        json!(-1),
        json!(1.5),
        json!(u64::MAX),
        json!(i64::MAX),
        json!(1e300),
        json!(""),
        json!("é"),
        json!("AA=="),
        json!([]),
        json!({}),
        json!({"epoch": 32720}),
        json!({"epoch": u64::MAX, "round": u64::MAX}),
        json!({"timestamp": "2023-09-28T07:49:28.896Z"}),
        json!({"timestamp": "9999-12-31T23:59:59.999Z"}),
        json!({"timestamp": "2023-09-28T07:49:28+9223372036854775807:00"}),
        json!({"timestamp": "0001-01-01T00:00:00+14:00"}),
        json!("F".repeat(300)),
    ];
    for request in requests.values() {
        let mut all = Vec::new();
        places(request, "", &mut all);
        others.extend(all.iter().filter_map(|at| request.pointer(at)).cloned());
    }
    others
}

/// How many run at once, each with its own requests.
const PARTS: usize = 4;

/// What a part of the cases was answered: how often each status, and a body for each failure.
#[derive(Debug, Default)]
struct Seen {
    answered: BTreeMap<(&'static str, u16), usize>,
    broken: BTreeMap<(&'static str, String), String>,
}

/// Every route's good request, then `count` changed ones chosen by `seed`.
async fn ask(rows: Vec<TableRow>, seed: u64, count: usize) -> Seen {
    let requests = requests::requests();
    let routes = routes();
    assert!(routes.len() > 30, "{routes:?}");
    let (_, mut api) = first_ones_and(1, false, &rows, (TOP, EPOCH));
    let mut others = others(&requests);
    for route in &routes {
        let request = requests.get(route);
        let request = request.unwrap_or_else(|| panic!("{route} has no request here"));
        let (status, answer) = api.post(route, request.to_string()).await;
        assert_eq!(status, 200, "{route}: {answer}");
        // Cursors as this program writes them, to be changed too.
        let mut all = Vec::new();
        places(&answer, "", &mut all);
        let cursors = all.iter().filter(|at| at.ends_with("next_cursor"));
        others.extend(cursors.filter_map(|at| answer.pointer(at)).cloned());
    }
    let mut rng = Rng(seed);
    let mut seen = Seen::default();
    for i in 0..count {
        let route = routes[i % routes.len()];
        let mut body = requests[route].clone();
        for _ in 0..rng.below(3) {
            swapped(&mut rng, &mut body, &others);
        }
        let mut body = body.to_string();
        if rng.below(2) == 0 {
            body = mutate(&mut rng, &body);
        }
        let mut times = 0;
        let (status, answer) = loop {
            let started = Instant::now();
            let answered = api.post(route, body.clone()).await;
            if started.elapsed() < SLOWEST {
                break answered;
            }
            times += 1;
            assert!(times < 3, "{route} {body}");
        };
        if status >= 500 {
            let failure = (route, answer["message"].to_string());
            seen.broken.entry(failure).or_insert(body);
        }
        *seen.answered.entry((route, status)).or_default() += 1;
        while api.asked.try_recv().is_ok() {}
    }
    seen
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whatever_the_body_every_route_answers_as_the_gateway_can() {
    let rows = rows();
    let mut parts = tokio::task::JoinSet::new();
    for part in 0..PARTS {
        let seed = 0x0bad_5eed_1234_5678 + part as u64;
        parts.spawn(ask(rows.clone(), seed, cases(CASES).div_ceil(PARTS)));
    }
    let mut answered: BTreeMap<(&str, u16), usize> = BTreeMap::new();
    for seen in parts.join_all().await {
        assert!(seen.broken.is_empty(), "{:#?}", seen.broken);
        for (what, times) in seen.answered {
            *answered.entry(what).or_default() += times;
        }
    }
    // Changing a request does not only spoil it: every route also answered some of them.
    for route in routes() {
        let good = answered.get(&(route, 200)).copied().unwrap_or_default();
        assert!(good > 0, "{route}: {answered:?}");
    }
}
