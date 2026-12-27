//! Transactions and selectors from before the rounds the index keeps, against mainnet's first
//! 2,000 transactions: the node tells their rounds, and the mainnet Gateway what to answer.

use super::*;

/// The most transactions an answer of [`FirstOnes`] holds: the node bounds the size of its own.
const AT_MOST: usize = 5;

/// A node that has mainnet's first transactions, from `kept_from` on.
#[derive(Debug)]
struct FirstOnes {
    recorded: Value,
    kept_from: u64,
    /// It has nothing, though it says it has what follows `kept_from`.
    has_nothing: bool,
    asked: mpsc::UnboundedSender<Asked>,
}

impl FirstOnes {
    /// A transaction of the kind the recorded one at `version` is, with its round.
    fn kind(&self, version: u64) -> Option<Value> {
        let kind = &self.recorded["kinds"][usize::try_from(version).unwrap() - 1];
        let name = kind.get(0)?;
        let mut transaction = json!({"type": name});
        if name == "RoundUpdate" {
            transaction["round_update_transaction"] = json!({
                "epoch": kind[1],
                "round_in_epoch": kind[2],
                "proposer_timestamp": {"unix_timestamp_ms": kind[3]},
            });
        }
        Some(json!({"ledger_transaction": transaction}))
    }

    /// The recorded transaction at `version`, or another's body with its kind.
    fn whole(&self, version: u64) -> Option<Value> {
        let transactions = &self.recorded["transactions"];
        if let Some(recorded) = transactions.get(version.to_string()) {
            return Some(recorded["node"].clone());
        }
        let kind = self.kind(version)?["ledger_transaction"].take();
        let of_a_user = kind["type"] == "User";
        let mut transaction = if of_a_user {
            self.recorded["user"].clone()
        } else {
            let mut other = transactions["1040"]["node"].clone();
            other["ledger_transaction"] = kind;
            other
        };
        transaction["resultant_state_identifiers"]["state_version"] = json!(version);
        Some(transaction)
    }
}

/// What it says of any one transaction: it takes it, runs it, or has it as the recorded one.
fn about_one(path: &str) -> Option<Value> {
    Some(match path {
        "/core/transaction/submit" => json!({"duplicate": false}),
        "/core/transaction/status" => json!({
            "intent_status": "CommittedSuccess",
            "known_payloads": [{"payload_hash_bech32m": "notarizedtransaction_rdx1", "state_version": 1040}],
        }),
        "/core/transaction/preview" | "/core/transaction/preview-v2" => json!({
            "at_ledger_state": {"state_version": 9},
            "receipt": {"status": "Succeeded"},
        }),
        _ => return None,
    })
}

impl CoreApi for FirstOnes {
    fn post(&self, path: &str, body: &[u8], within: Duration) -> NodeAnswer {
        let body: Value = serde_json::from_slice(body).unwrap();
        let _ = self.asked.send((path.to_owned(), body.clone(), within));
        let answer = if let Some(answer) = about_one(path) {
            answer
        } else if path == "/core/status/network-status" {
            if self.kept_from > 1 {
                return pruned_genesis();
            }
            json!({"post_genesis_state_identifier": {"state_version": 647}})
        } else {
            let number = |name: &str| body[name].as_u64().unwrap();
            let (from, limit) = (number("from_state_version"), number("limit"));
            if self.has_nothing || from < self.kept_from {
                let (status, answer) = pruned(self.kept_from);
                return Ok((status, answer.to_string().into_bytes()));
            }
            let one = |version| match (from, limit) {
                _ if body["sbor_format_options"]["raw"] == true => self.whole(version),
                (2, 1) if body["substate_format_options"]["typed"] == true => {
                    Some(self.recorded["genesis"].clone())
                }
                _ => self.kind(version),
            };
            let given = (from..from + limit).map_while(one).take(AT_MOST);
            json!({"transactions": given.collect::<Vec<_>>()})
        };
        Ok((200, answer.to_string().into_bytes()))
    }
}

/// The recorded data, and an API over an index whose rounds start at the last recorded one.
fn first_ones(kept_from: u64) -> (Value, Api) {
    first_ones_and(kept_from, false, &[], (LATE, EPOCH))
}

/// The same with more `rows` in the index, which ends at `ledger`, and maybe a node that
/// `has_nothing`.
pub(in crate::http::tests) fn first_ones_and(
    kept_from: u64,
    has_nothing: bool,
    rows: &[TableRow],
    ledger: (u64, u64),
) -> (Value, Api) {
    first_ones_of(recorded(), kept_from, has_nothing, rows, ledger)
}

fn recorded() -> Value {
    let path = radixd_testdata::mainnet_dir().join("../gateway-mainnet/old-rounds.json.zst");
    let mut all: Value = serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
    // A whole transaction of a user, for those of which only the kind was recorded.
    let user = &committed_details::recorded().cases[0]["stream"]["transactions"][0];
    all["user"] = user.clone();
    all
}

/// The same with a node that answers from `recorded`.
fn first_ones_of(
    recorded: Value,
    kept_from: u64,
    has_nothing: bool,
    rows: &[TableRow],
    ledger: (u64, u64),
) -> (Value, Api) {
    let kinds = recorded["kinds"].as_array().unwrap();
    assert_eq!(kinds.len(), 2000);
    let last = kinds
        .iter()
        .rposition(|kind| kind[0] == "RoundUpdate")
        .unwrap();
    let number = |n: usize| kinds[last][n].as_u64().unwrap();
    let round = RoundInfo {
        epoch: number(1),
        round: number(2),
        proposer_timestamp_ms: i64::try_from(number(3)).unwrap(),
    };
    let first = last as u64 + 1;
    let mut all = vec![
        (
            Table::Round,
            first.to_be_bytes().to_vec(),
            round.to_bytes().to_vec(),
        ),
        (Table::Checkpoint, SEEDED_AT.to_vec(), u64_value(first)),
    ];
    all.extend_from_slice(rows);
    let told = recorded.clone();
    let api = Api::with_node(&all, ledger, NetworkDefinition::mainnet(), |asked| {
        Arc::new(FirstOnes {
            recorded: told,
            kept_from,
            has_nothing,
            asked,
        })
    });
    (recorded, api)
}

fn first_from(selector: &Value) -> Value {
    json!({
        "from_ledger_state": selector,
        "order": "Asc",
        "kind_filter": "All",
        "limit_per_page": 1,
    })
}

#[tokio::test]
async fn an_old_selector_starts_where_the_gateway_starts() {
    let (recorded, api) = first_ones(1);
    let cases = recorded["from"].as_array().unwrap();
    assert_eq!(cases.len(), 13);
    for case in cases {
        let request = first_from(&case["from"]).to_string();
        let (status, answer) = api.post(ROUTE, request).await;
        assert_eq!(
            u64::from(status),
            case["status"].as_u64().unwrap(),
            "{case}: {answer}"
        );
        if case["item"].is_null() {
            assert_eq!(answer["details"], case["error"], "{case}");
            continue;
        }
        let item = &answer["items"][0];
        for (name, want) in case["item"].as_object().unwrap() {
            assert_eq!(&item[name], want, "{case}: {name}");
        }
    }
}

/// The genesis, which is in no round, the transaction that ends an epoch and the one after it.
#[tokio::test]
async fn old_transactions_that_are_no_users_are_told_as_by_the_gateway() {
    let (recorded, api) = first_ones(1);
    for (version, told) in recorded["transactions"].as_object().unwrap() {
        let version: u64 = version.parse().unwrap();
        let mut request = first_from(&json!({"state_version": version}));
        request["opt_ins"] = json!({"receipt_output": true});
        let answer = page(&api, request).await;
        assert_eq!(answer["items"][0], given(&told["gateway"]), "{version}");
    }
}

/// On a node that has pruned the start of the ledger, a selector before what it has lets in all
/// of that, and says so; one after it is found as in a whole one.
#[tokio::test]
async fn an_old_selector_on_a_pruned_node_starts_no_earlier_than_the_node() {
    // The first starts a round, the other is in one that starts before it.
    for kept_from in [855, 856] {
        let (recorded, api) = first_ones(kept_from);
        let kinds = &recorded["kinds"];
        let starts = |v: &u64| kinds[usize::try_from(*v).unwrap() - 1][0] == "RoundUpdate";
        let first = (kept_from..).find(starts).unwrap();
        for (selector, want, misses) in [
            (json!({"epoch": 32716}), first, true),
            (json!({"epoch": 32718}), first, true),
            (json!({"timestamp": "2020-01-01T00:00:00Z"}), first, true),
            (json!({"epoch": 32718, "round": 500}), 1039, false),
            (json!({"epoch": 32719, "round": 17}), 1055, false),
            (json!({"epoch": 32720}), 1473, false),
            (
                json!({"timestamp": "2023-09-28T07:49:28.896Z"}),
                1041,
                false,
            ),
        ] {
            let request = first_from(&selector).to_string();
            let (status, headers, answer) = api.post_for_headers(ROUTE, request).await;
            assert_eq!(status, 200, "{kept_from} {selector}: {answer}");
            assert_eq!(versions_in(&answer), [want], "{kept_from} {selector}");
            let said = headers.get("radixd-history-from");
            let said = said.map(|v| v.to_str().unwrap().to_owned());
            let want = misses.then(|| first.to_string());
            assert_eq!(said, want, "{kept_from} {selector}");
        }
        // Between two rounds of an epoch it has: there is no such round.
        let request = first_from(&json!({"epoch": 32718, "round": 501})).to_string();
        assert_eq!(api.post(ROUTE, request).await.0, 400);
    }
}

/// The node is asked about a few places of its ledger, not about one after another.
#[tokio::test]
async fn an_old_selector_is_found_with_few_questions() {
    let (_, mut api) = first_ones(1);
    let request = first_from(&json!({"epoch": 32720})).to_string();
    let (status, answer) = api.post(ROUTE, request).await;
    assert_eq!((status, versions_in(&answer)), (200, vec![1473]));
    let asked = std::iter::from_fn(|| api.asked.try_recv().ok()).count();
    assert!(asked <= 40, "{asked}");
}

/// Each transaction of the genesis is megabytes in the node's answer: the only one it is asked
/// for is the one that sets the clock.
#[tokio::test]
async fn the_genesis_is_not_read_for_a_round() {
    for version in [2, 3, 646, 647, 648, 650] {
        let (_, mut api) = first_ones(1);
        let request = first_from(&json!({"state_version": version})).to_string();
        assert_eq!(api.post(ROUTE, request).await.0, 200, "{version}");
        // The page itself asks for `version`, with the raw bytes.
        while let Ok((path, body, _)) = api.asked.try_recv() {
            let from = body["from_state_version"].as_u64();
            let of_the_page = body["sbor_format_options"]["raw"] == true;
            assert!(
                path != "/core/stream/transactions"
                    || of_the_page
                    || from == Some(2) && body["limit"] == 1
                    || from >= Some(648),
                "{version}: {body}"
            );
        }
    }
}

/// A node that refuses the very version it says it starts at ends the search, with an error.
#[tokio::test]
async fn a_node_that_contradicts_itself_does_not_keep_the_search_going() {
    let kept_from = 1999;
    let (_, api) = first_ones_and(kept_from, true, &[], (LATE, EPOCH));
    let request = first_from(&json!({"epoch": 32720})).to_string();
    let answered = tokio::time::timeout(Duration::from_secs(20), api.post(ROUTE, request)).await;
    let (status, answer) = answered.expect("the search does not end");
    assert_eq!(status, 500, "{answer}");
}

/// Nor does such a node keep a page being looked for again and again.
#[tokio::test]
async fn a_node_that_contradicts_itself_does_not_keep_a_page_going() {
    let kept_from = 1999;
    let (_, mut api) = first_ones_and(kept_from, true, &[], (LATE, EPOCH));
    let request = first_from(&json!({"state_version": 1})).to_string();
    let answered = tokio::time::timeout(Duration::from_secs(20), api.post(ROUTE, request)).await;
    let (status, answer) = answered.expect("the page does not end");
    assert_eq!(status, 500, "{answer}");
    let from = |(path, body, _): Asked| {
        (path == "/core/stream/transactions").then(|| body["from_state_version"].clone())
    };
    let asked = std::iter::from_fn(|| api.asked.try_recv().ok());
    let asked: Vec<_> = asked.filter_map(from).collect();
    assert_eq!(
        asked,
        [1, kept_from],
        "looked for again once, from where it says"
    );
}

/// A genesis that does not set the clock, as no ledger's: an error, not a made-up round.
#[tokio::test]
async fn a_genesis_without_a_clock_is_an_error() {
    let mut recorded = recorded();
    recorded["genesis"] = json!({});
    let (_, api) = first_ones_of(recorded, 1, false, &[], (LATE, EPOCH));
    let request = first_from(&json!({"state_version": 3})).to_string();
    let (status, answer) = api.post(ROUTE, request).await;
    assert_eq!(status, 500, "{answer}");
}

/// A transaction's round takes the node a question or two besides it: once it is kept with it,
/// the same page asks for nothing.
#[tokio::test]
async fn a_round_the_node_told_is_kept_with_its_transaction() {
    let (recorded, mut api) = first_ones(1);
    let of_a_user = |v: &u64| recorded["kinds"][usize::try_from(*v).unwrap() - 1][0] == "User";
    let request = json!({
        "cursor": cursor_of((1000..).find(of_a_user).unwrap()),
        "order": "Asc",
        "kind_filter": "All",
        "limit_per_page": 1,
    });
    let first = page(&api, request.clone()).await;
    assert_eq!(versions_in(&first).len(), 1);
    assert!(std::iter::from_fn(|| api.asked.try_recv().ok()).count() > 1);
    let again = page(&api, request).await;
    assert_eq!(again["items"], first["items"]);
    assert!(api.asked.try_recv().is_err());
}
