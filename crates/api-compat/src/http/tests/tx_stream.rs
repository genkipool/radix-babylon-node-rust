//! `/stream/transactions`, against real mainnet transactions: the index's markers name them, a
//! ledger answers for them as a node does, and each must be told as the mainnet Gateway told it.

use std::collections::BTreeMap;
use std::time::Duration;

use radixd_index_store::{MARKERS_FROM, Marker, SEEDED_AT, marker_key, u64_value};
use tokio::sync::mpsc;

use super::committed_details::{LATE, Recorded, given, pruned, recorded, version_of};
use super::submit::{Api, Asked, EPOCH, TableRow, one_genesis_transaction, pruned_genesis};
use super::*;
use crate::http::{CoreApi, NodeAnswer};
use crate::tx_stream::cursor_of;

mod asked_of_the_node;
mod bounded;
pub(super) mod old_rounds;

const ROUTE: &str = "/stream/transactions";

/// Where a transaction's padding goes, put in once it is text: megabytes are slow to write.
const PADDING: &str = "<padding>";

/// A node that has the recorded transactions, and the rounds before each.
#[derive(Debug, Clone, Default)]
struct Ledger {
    transactions: BTreeMap<u64, Value>,
    rounds: BTreeMap<u64, Value>,
    /// The most transactions an answer holds, whatever it is asked for.
    at_most: usize,
    /// The first version it has: what is before is pruned.
    kept_from: u64,
    /// Bytes each whole transaction has besides the recorded ones, in what is told of it or not.
    padding: usize,
    padding_told: bool,
}

#[derive(Debug)]
struct LedgerNode {
    ledger: Ledger,
    asked: mpsc::UnboundedSender<Asked>,
}

impl CoreApi for LedgerNode {
    fn post(&self, path: &str, body: &[u8], within: Duration) -> NodeAnswer {
        if path == "/core/status/network-status" {
            return match self.ledger.kept_from {
                0 | 1 => one_genesis_transaction(),
                _ => pruned_genesis(),
            };
        }
        let body: Value = serde_json::from_slice(body).unwrap();
        let number = |name: &str| body[name].as_u64().unwrap();
        let (from, limit) = (number("from_state_version"), number("limit"));
        let whole = body["sbor_format_options"]["raw"] == true;
        let _ = self.asked.send((path.to_owned(), body, within));
        if from < self.ledger.kept_from {
            let (status, answer) = pruned(self.ledger.kept_from);
            return Ok((status, answer.to_string().into_bytes()));
        }
        let answer = match self.ledger.rounds.get(&(from + limit)) {
            Some(rounds) if !self.ledger.transactions.contains_key(&from) => rounds.clone(),
            _ => {
                let held = (from..from + limit)
                    .map_while(|version| self.ledger.transactions.get(&version))
                    .take(self.ledger.at_most)
                    .cloned()
                    .map(|mut transaction| {
                        if whole && self.ledger.padding > 0 {
                            let padding = json!(PADDING);
                            if self.ledger.padding_told {
                                transaction["receipt"]["output"] = json!([padding]);
                            } else {
                                transaction["padding"] = padding;
                            }
                        }
                        transaction
                    });
                json!({"transactions": held.collect::<Vec<_>>()})
            }
        };
        let padding = "0".repeat(self.ledger.padding);
        let answer = answer.to_string().replace(PADDING, &padding);
        Ok((200, answer.into_bytes()))
    }
}

fn ledger_of(recorded: &Recorded) -> Ledger {
    let mut ledger = Ledger {
        at_most: 100,
        ..Ledger::default()
    };
    for case in &recorded.cases {
        let version = version_of(case);
        let transaction = case["stream"]["transactions"][0].clone();
        ledger.transactions.insert(version, transaction);
        ledger.rounds.insert(version, case["rounds"].clone());
    }
    ledger
}

fn marked(marker: Marker, version: u64) -> TableRow {
    (Table::TxMarker, marker_key(marker, version), Vec::new())
}

/// The recorded rows, with every recorded transaction marked as a user's.
fn rows_of(recorded: &Recorded) -> Vec<TableRow> {
    let versions = recorded.cases.iter().map(version_of);
    let users = versions.map(|version| marked(Marker::User, version));
    recorded.rows.iter().cloned().chain(users).collect()
}

/// The same in an index that has followed from the first of them: it keeps a round for each, and
/// a request may be answered as of any version since.
fn followed(recorded: &Recorded) -> Vec<TableRow> {
    let mut rows = rows_of(recorded);
    for case in &recorded.cases {
        let version = version_of(case);
        let round = RoundInfo {
            epoch: case["gateway"]["epoch"].as_u64().unwrap(),
            round: case["gateway"]["round"].as_u64().unwrap(),
            proposer_timestamp_ms: ROUND_MS,
        };
        rows.push((
            Table::Round,
            version.to_be_bytes().to_vec(),
            round.to_bytes().to_vec(),
        ));
    }
    let first = version_of(&recorded.cases[0]);
    rows.push((Table::Checkpoint, SEEDED_AT.to_vec(), u64_value(first)));
    rows
}

fn api(rows: &[TableRow], ledger: Ledger) -> Api {
    api_at(LATE, rows, ledger)
}

fn api_at(version: u64, rows: &[TableRow], ledger: Ledger) -> Api {
    let network = NetworkDefinition::mainnet();
    Api::with_node(rows, (version, EPOCH), network, |asked| {
        Arc::new(LedgerNode { ledger, asked })
    })
}

async fn page(api: &Api, request: Value) -> Value {
    let (status, answer) = api.post(ROUTE, request.to_string()).await;
    assert_eq!(status, 200, "{request}: {answer}");
    answer
}

fn versions_in(answer: &Value) -> Vec<u64> {
    let items = answer["items"].as_array().unwrap().iter();
    items
        .map(|item| item["state_version"].as_u64().unwrap())
        .collect()
}

/// The versions `request` finds, over all its pages.
async fn found(api: &Api, mut request: Value) -> Vec<u64> {
    let mut versions = Vec::new();
    loop {
        let answer = page(api, request.clone()).await;
        versions.extend(versions_in(&answer));
        match answer.get("next_cursor") {
            Some(next) => request["cursor"] = next.clone(),
            None => return versions,
        }
    }
}

#[tokio::test]
async fn each_transaction_is_told_as_by_the_gateway_in_the_order_asked_for() {
    let recorded = recorded();
    let api = api(&rows_of(&recorded), ledger_of(&recorded));
    // The two oldest were recorded without `detailed_events` (nor the rows they need), the others
    // with every opt-in.
    for (cases, like) in [(&recorded.cases[..], 0), (&recorded.cases[2..], 2)] {
        let opt_ins = &recorded.cases[like]["request"]["opt_ins"];
        let mut want: Vec<Value> = cases.iter().map(|case| given(&case["gateway"])).collect();
        if opt_ins.get("detailed_events").is_none() {
            for transaction in &mut want {
                let receipt = transaction["receipt"].as_object_mut().unwrap();
                receipt.remove("detailed_events");
            }
        }
        for order in ["Asc", "Desc"] {
            let request = json!({
                "order": order,
                "opt_ins": opt_ins,
                "from_ledger_state": {"state_version": version_of(&cases[0])},
            });
            let answer = page(&api, request).await;
            assert_eq!(answer["ledger_state"]["state_version"], LATE);
            assert!(answer.get("next_cursor").is_none());
            let items = answer["items"].as_array().unwrap();
            assert_eq!(items.len(), want.len());
            for (item, want) in items.iter().zip(&want) {
                assert_eq!(item, want, "{order} {}", want["state_version"]);
            }
            want.reverse();
        }
    }
}

#[tokio::test]
async fn pages_follow_one_another_until_the_last() {
    let recorded = recorded();
    let api = api(&rows_of(&recorded), ledger_of(&recorded));
    let mut want: Vec<u64> = recorded.cases.iter().map(version_of).collect();
    for order in ["Asc", "Desc"] {
        for limit in [1, 3, 8, 100] {
            let request = json!({"order": order, "limit_per_page": limit});
            let first = page(&api, request.clone()).await;
            // The cursor is the next page's first version, as the Gateway's.
            let next = want.get(limit).map(|version| json!(cursor_of(*version)));
            assert_eq!(first.get("next_cursor"), next.as_ref(), "{order} {limit}");
            assert_eq!(versions_in(&first).len(), limit.min(8));
            assert_eq!(found(&api, request).await, want, "{order} {limit}");
        }
        want.reverse();
    }
    // Without an order, the newest first.
    want.reverse();
    assert_eq!(found(&api, json!({})).await, want);
}

#[tokio::test]
async fn a_request_looks_between_its_two_ledger_states_and_from_its_cursor() {
    let recorded = recorded();
    let api = api(&followed(&recorded), ledger_of(&recorded));
    let all: Vec<u64> = recorded.cases.iter().map(version_of).collect();
    let (from, to) = (all[2], all[5]);
    let between = json!({
        "order": "Asc",
        "from_ledger_state": {"state_version": from},
        "at_ledger_state": {"state_version": to},
    });
    assert_eq!(found(&api, between.clone()).await, all[2..=5]);
    let mut just_inside = between.clone();
    just_inside["from_ledger_state"]["state_version"] = json!(from + 1);
    just_inside["at_ledger_state"]["state_version"] = json!(to - 1);
    assert_eq!(found(&api, just_inside).await, all[3..=4]);

    let with = |order: &str, cursor: &str| {
        let mut request = between.clone();
        request["order"] = json!(order);
        request["cursor"] = json!(cursor);
        request
    };
    let cursor = cursor_of(all[4]);
    assert_eq!(found(&api, with("Asc", &cursor)).await, all[4..=5]);
    let down: Vec<u64> = all[2..=4].iter().rev().copied().collect();
    assert_eq!(found(&api, with("Desc", &cursor)).await, down);
    // One past the end is the end going down, and leaves nothing going up.
    let past = cursor_of(LATE + 1);
    let down: Vec<u64> = all[2..=5].iter().rev().copied().collect();
    assert_eq!(found(&api, with("Desc", &past)).await, down);
    assert!(found(&api, with("Asc", &past)).await.is_empty());
    // One below every version: `{"v":-5}`.
    assert!(found(&api, with("Desc", "eyJ2IjotNX0=")).await.is_empty());

    let mut turned = between;
    turned["from_ledger_state"]["state_version"] = json!(to + 1);
    assert!(found(&api, turned).await.is_empty());
}

#[tokio::test]
async fn filters_are_crossed_and_an_entity_not_there_yet_has_none() {
    let recorded = recorded();
    let all: Vec<u64> = recorded.cases.iter().map(version_of).collect();
    let account = node(EntityType::GlobalAccount, 1);
    let absent = node(EntityType::GlobalAccount, 2);
    let mut rows = followed(&recorded);
    rows.push((
        Table::GlobalEntity,
        account.as_bytes().to_vec(),
        u64_value(all[1]),
    ));
    for version in &all[1..=4] {
        rows.push(marked(Marker::Affected(account.0), *version));
        rows.push(marked(Marker::Affected(absent.0), *version));
    }
    rows.push(marked(Marker::Failed, all[1]));
    let api = api(&rows, ledger_of(&recorded));
    let encoder = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let affected = |entity: NodeId| {
        let address = encoder.encode(entity.as_bytes()).unwrap();
        json!({"order": "Asc", "affected_global_entities_filter": [address]})
    };
    let request = affected(account);
    assert_eq!(found(&api, request.clone()).await, all[1..=4]);
    for (status, want) in [("Failure", &all[1..=1]), ("Success", &all[2..=4])] {
        let mut request = request.clone();
        request["transaction_status_filter"] = json!(status);
        assert_eq!(found(&api, request).await, want, "{status}");
    }
    assert!(found(&api, affected(absent)).await.is_empty());
    // Before the account was there, nothing is looked for.
    for (at, want) in [(all[1] - 1, &all[..0]), (all[1], &all[1..=1])] {
        let mut request = request.clone();
        request["at_ledger_state"] = json!({"state_version": at});
        assert_eq!(found(&api, request).await, want, "at {at}");
    }
}

/// An answer that older transactions may be missing from says where this node's begin, be it
/// the index that starts there or the node, which pruned what the index still marks; one that has
/// all it was asked for does not.
#[tokio::test]
async fn an_answer_that_may_miss_older_transactions_says_so() {
    let recorded = recorded();
    let all: Vec<u64> = recorded.cases.iter().map(version_of).collect();
    let kept_from = all[3];
    let mut marked_from_there = rows_of(&recorded);
    marked_from_there.push((
        Table::Checkpoint,
        MARKERS_FROM.to_vec(),
        u64_value(kept_from),
    ));
    let whole = ledger_of(&recorded);
    let pruned = Ledger {
        kept_from,
        ..whole.clone()
    };
    let index_starts = api(&marked_from_there, whole);
    let node_starts = api(&followed(&recorded), pruned);
    let from = |version: u64| json!({"state_version": version});
    for (request, count, misses) in [
        (json!({"order": "Asc"}), 5, [true, true]),
        (
            json!({"order": "Asc", "limit_per_page": 2}),
            2,
            [true, true],
        ),
        (json!({"order": "Desc"}), 5, [true, true]),
        // The newest two are the newest two, whatever is older.
        (
            json!({"order": "Desc", "limit_per_page": 2}),
            2,
            [false, false],
        ),
        (
            json!({"order": "Asc", "from_ledger_state": from(kept_from)}),
            5,
            [false, false],
        ),
        (
            json!({"order": "Desc", "from_ledger_state": from(kept_from)}),
            5,
            [false, false],
        ),
        // An index that has the one before knows that nothing is missing.
        (
            json!({"order": "Desc", "from_ledger_state": from(kept_from - 1)}),
            5,
            [true, false],
        ),
        (
            json!({"order": "Asc", "cursor": cursor_of(all[4])}),
            4,
            [false, false],
        ),
    ] {
        for (api, misses) in [&index_starts, &node_starts].into_iter().zip(misses) {
            let (status, headers, answer) = api.post_for_headers(ROUTE, request.to_string()).await;
            assert_eq!(status, 200, "{request}");
            assert_eq!(versions_in(&answer).len(), count, "{request}");
            let said = headers.get("radixd-history-from");
            let want = misses.then(|| kept_from.to_string());
            assert_eq!(
                said.map(|v| v.to_str().unwrap()),
                want.as_deref(),
                "{request}"
            );
        }
    }
}
