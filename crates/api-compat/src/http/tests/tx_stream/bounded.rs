//! What a page may hold: a few transactions of the ledger are megabytes each.

use super::asked_of_the_node::stretches_asked;
use super::*;

const MIB: usize = 1 << 20;

/// A ledger of `count` users' transactions, one after another, each with `padding` more bytes
/// than the recorded one it copies; an answer holds `at_most`. With the index that marks them,
/// and the first of them.
pub(super) fn heavy(count: u64, padding: usize, at_most: usize) -> (Vec<TableRow>, Ledger, u64) {
    let recorded = recorded();
    let first = version_of(&recorded.cases[0]);
    let mut ledger = ledger_of(&recorded);
    let mut rows = recorded.rows.clone();
    (ledger.padding, ledger.at_most) = (padding, at_most);
    for version in first..first + count {
        let mut copy = ledger.transactions[&first].clone();
        copy["resultant_state_identifiers"]["state_version"] = json!(version);
        ledger.transactions.insert(version, copy);
        rows.push(marked(Marker::User, version));
    }
    for case in &recorded.cases {
        rows.push((
            Table::Round,
            version_of(case).to_be_bytes().to_vec(),
            RoundInfo {
                epoch: EPOCH,
                round: 1,
                proposer_timestamp_ms: ROUND_MS,
            }
            .to_bytes()
            .to_vec(),
        ));
    }
    (rows, ledger, first)
}

/// The pages of `count` transactions of `padding` MiB, told or not, hold `by_page` each, and the
/// next goes on where one ends: every transaction is told once, in both orders.
async fn paged(count: u64, padding: usize, told: bool, by_page: usize) {
    paged_in(1, count, padding, told, by_page).await;
}

/// The same with answers of `at_most` transactions.
async fn paged_in(at_most: usize, count: u64, padding: usize, told: bool, by_page: usize) {
    let (rows, mut ledger, first) = heavy(count, padding * MIB, at_most);
    ledger.padding_told = told;
    let api = api(&rows, ledger);
    let mut want: Vec<u64> = (first..first + count).collect();
    for order in ["Asc", "Desc"] {
        let mut request = json!({"order": order});
        for part in want.chunks(by_page) {
            let answer = page(&api, request.clone()).await;
            assert_eq!(versions_in(&answer), part, "{order}");
            match answer.get("next_cursor") {
                Some(next) => request["cursor"] = next.clone(),
                None => assert_eq!(part.last(), want.last(), "{order}"),
            }
        }
        want.reverse();
    }
}

#[tokio::test]
async fn a_page_ends_with_the_transaction_that_takes_its_answer_past_32_mib() {
    paged(9, 10, true, 4).await;
}

#[tokio::test]
async fn a_transaction_larger_than_an_answer_may_be_is_told_alone() {
    paged(2, 33, true, 1).await;
}

#[tokio::test]
async fn a_page_ends_once_it_has_read_96_mib_of_the_node() {
    paged(4, 33, false, 3).await;
}

/// The node gives eight at once, and the page has all it may before the last of them.
#[tokio::test]
async fn a_page_ends_in_the_middle_of_an_answer_of_the_node() {
    paged_in(8, 8, 5, true, 7).await;
    paged_in(8, 8, 14, false, 7).await;
}

/// Several small ones are told in one turn, and the page has all it may after the first of them.
#[tokio::test]
async fn a_page_ends_in_the_middle_of_a_turn() {
    let (rows, mut ledger, first) = heavy(6, 0, 8);
    // Three take nearly all there is for a page, and the small ones the rest.
    let large = (32 * MIB - (32 << 10)) / 3;
    for version in first..first + 6 {
        let size = if version < first + 3 { large } else { 60 << 10 };
        let copy = ledger.transactions.get_mut(&version).unwrap();
        copy["receipt"]["output"] = json!(["0".repeat(size)]);
    }
    let api = api(&rows, ledger);
    let mut request = json!({"order": "Asc"});
    let answer = page(&api, request.clone()).await;
    let want: Vec<u64> = (first..first + 6).collect();
    assert_eq!(versions_in(&answer), want[..4]);
    request["cursor"] = answer["next_cursor"].clone();
    assert_eq!(versions_in(&page(&api, request).await), want[4..]);
}

/// Going down, the versions a page that ended early leaves out are not missing from the node.
#[tokio::test]
async fn a_page_that_ends_early_going_down_misses_none() {
    let (mut rows, mut ledger, first) = heavy(5, 10 * MIB, 1);
    ledger.padding_told = true;
    rows.push((Table::Checkpoint, MARKERS_FROM.to_vec(), u64_value(first)));
    let api = api(&rows, ledger);
    let mut request = json!({"order": "Desc"});
    for said in [false, true] {
        let (status, headers, answer) = api.post_for_headers(ROUTE, request.to_string()).await;
        assert_eq!(status, 200);
        assert_eq!(headers.contains_key("radixd-history-from"), said);
        request["cursor"] = answer["next_cursor"].clone();
    }
}

/// Neighbours are asked for eight at a time, and no further ahead than eight answers.
#[tokio::test]
async fn a_long_stretch_is_asked_for_by_parts() {
    let (rows, ledger, first) = heavy(20, 0, 100);
    for (order, parts) in [
        ("Asc", [(first, 8), (first + 8, 8), (first + 16, 4)]),
        ("Desc", [(first, 4), (first + 4, 8), (first + 12, 8)]),
    ] {
        let mut api = api(&rows, ledger.clone());
        let answer = page(&api, json!({"order": order})).await;
        assert_eq!(versions_in(&answer).len(), 20);
        assert_eq!(asked_of_the_node::stretches_asked(&mut api), parts);
    }
    // Of a page that ends at its fourth transaction, little more is read.
    let (rows, mut ledger, _) = heavy(100, 10 * MIB, 1);
    ledger.padding_told = true;
    let mut api = api(&rows, ledger);
    assert_eq!(versions_in(&page(&api, json!({})).await).len(), 4);
    let asked = asked_of_the_node::stretches_asked(&mut api).len();
    assert!(asked <= 8 + 4, "{asked}");
}

/// Many pages at once, each longer than what may be held, are all told.
#[tokio::test(flavor = "multi_thread")]
async fn many_long_pages_at_once_all_end() {
    let (rows, ledger, first) = heavy(200, 0, 100);
    // One in two, so that each is asked for alone.
    let rows: Vec<TableRow> = rows
        .into_iter()
        .enumerate()
        .filter_map(|(n, row)| (row.0 != Table::TxMarker || n % 2 == 0).then_some(row))
        .collect();
    let api = Arc::new(api(&rows, ledger));
    let mut pages = tokio::task::JoinSet::new();
    for _ in 0..16 {
        let api = Arc::clone(&api);
        pages.spawn(async move { versions_in(&page(&api, json!({"order": "Asc"})).await) });
    }
    while let Some(versions) = pages.join_next().await {
        let versions = versions.unwrap();
        assert_eq!(versions.len(), 100);
        assert!(versions.is_sorted() && versions[0] - first < 2);
    }
}

/// What the node gave is told in turns of 128 KiB, or of one transaction, so that nobody waits for
/// a whole page of someone else's; and what was told once is not told again.
#[tokio::test]
async fn a_page_of_kept_transactions_takes_a_turn_for_each_little_it_tells() {
    let turns = |padding: usize| async move {
        let (rows, ledger, _) = heavy(8, padding, 100);
        let mut api = api(&rows, ledger);
        page(&api, json!({})).await;
        assert!(!stretches_asked(&mut api).is_empty());
        let mut turns = Vec::new();
        let mut answers = Vec::new();
        // The node is asked for the same, and the answer says more.
        for _ in 0..2 {
            let paid = Arc::new(crate::cost::tests::Paid::default());
            let events = page(&api, json!({"opt_ins": {"receipt_events": true}}));
            let answer = crate::cost::paid_by(Arc::clone(&paid) as _, events).await;
            assert_eq!(versions_in(&answer).len(), 8);
            answers.push(answer["items"].clone());
            turns.push(paid.0.lock().unwrap().len());
        }
        assert_eq!(stretches_asked(&mut api), []);
        assert_eq!(answers[0], answers[1]);
        turns
    };
    let little = turns(0).await;
    assert_eq!(little[0], little[1]);
    // Two of 100 KiB and more at a turn, or one of 200.
    assert_eq!(turns(100 << 10).await, [little[0] + 3, little[0]]);
    assert_eq!(turns(200 << 10).await, [little[0] + 7, little[0]]);
}
