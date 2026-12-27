//! What the node is asked for, and what a node that does not give it leads to.

use super::*;

/// The versions the node was asked for, with how many from each.
pub(super) fn stretches_asked(api: &mut Api) -> Vec<(u64, u64)> {
    let mut asked = Vec::new();
    while let Ok((path, body, within)) = api.asked.try_recv() {
        assert_eq!(path, "/core/stream/transactions");
        assert_eq!(within.as_secs(), 10);
        // Not the looks for a round, which want no raw transaction.
        if body["sbor_format_options"]["raw"] == true {
            let number = |name: &str| body[name].as_u64().unwrap();
            asked.push((number("from_state_version"), number("limit")));
        }
    }
    asked.sort_unstable();
    asked
}

/// Versions that follow one another are asked of the node together, and one by one when they do
/// not fit in an answer.
#[tokio::test]
async fn neighbours_are_asked_for_together_until_all_are_given() {
    let recorded = recorded();
    let first = version_of(&recorded.cases[0]);
    let far = version_of(&recorded.cases[1]);
    let mut ledger = ledger_of(&recorded);
    let mut rows = followed(&recorded);
    for version in first..first + 5 {
        let mut copy = ledger.transactions[&first].clone();
        copy["resultant_state_identifiers"]["state_version"] = json!(version);
        ledger.transactions.insert(version, copy);
        rows.push(marked(Marker::User, version));
    }
    let mut want: Vec<u64> = (first..first + 5).chain([far]).collect();
    want.reverse();
    for (at_most, asked) in [
        (100, vec![(first, 5), (far, 1)]),
        (
            2,
            vec![
                (first, 1),
                (first, 5),
                (first + 1, 1),
                (first + 2, 1),
                (first + 3, 1),
                (first + 4, 1),
                (far, 1),
            ],
        ),
    ] {
        ledger.at_most = at_most;
        let mut api = api(&rows, ledger.clone());
        let request = json!({"at_ledger_state": {"state_version": far}});
        assert_eq!(versions_in(&page(&api, request).await), want);
        assert_eq!(stretches_asked(&mut api), asked);
    }
}

#[tokio::test]
async fn an_empty_page_asks_the_node_for_nothing() {
    let recorded = recorded();
    let mut api = api(&recorded.rows, ledger_of(&recorded));
    let answer = page(&api, json!({})).await;
    assert_eq!(answer["items"], json!([]));
    assert!(answer.get("next_cursor").is_none());
    assert!(api.asked.try_recv().is_err());
}

/// The index's own round is told when it keeps it, without asking the node.
#[tokio::test]
async fn the_round_is_the_indexs_when_it_keeps_it() {
    let recorded = recorded();
    let case = &recorded.cases[0];
    let version = version_of(case);
    let mut api = api_at(version, &rows_of(&recorded), ledger_of(&recorded));
    let answer = page(&api, json!({})).await;
    assert_eq!(answer["items"][0]["epoch"], EPOCH);
    assert_eq!(answer["items"][0]["round"], 4);
    assert!(api.asked.recv().await.is_some());
    assert!(api.asked.try_recv().is_err());
}

#[tokio::test]
async fn a_node_that_does_not_give_a_transaction_is_an_error() {
    let recorded = recorded();
    let rows = rows_of(&recorded);
    let first = version_of(&recorded.cases[0]);
    let lost = |ledger: &mut Ledger| {
        ledger.transactions.remove(&first);
    };
    let unread = |ledger: &mut Ledger| {
        ledger.transactions.get_mut(&first).unwrap()["receipt"]["status"] = json!("Other");
    };
    let of_no_kind = |ledger: &mut Ledger| {
        ledger.transactions.get_mut(&first).unwrap()["ledger_transaction"] = json!({});
    };
    let no_round = |ledger: &mut Ledger| ledger.rounds.clear();
    let spoils: [&dyn Fn(&mut Ledger); 4] = [&lost, &unread, &of_no_kind, &no_round];
    for (n, spoil) in spoils.into_iter().enumerate() {
        let mut ledger = ledger_of(&recorded);
        spoil(&mut ledger);
        let api = api(&rows, ledger);
        let (status, answer) = api.post(ROUTE, "{}".to_owned()).await;
        assert_eq!(status, 500, "{n}");
        assert_eq!(answer["details"]["type"], "InternalServerError");
    }
}

/// The questions to the node are most of what a page costs, and are asked ahead in tasks apart.
#[tokio::test]
async fn whoever_asks_for_a_page_pays_for_each_question_to_the_node() {
    use crate::cost::tests::Paid;
    let recorded = recorded();
    let mut api = api(&followed(&recorded), ledger_of(&recorded));
    let paid = Arc::new(Paid::default());
    let payer = Arc::clone(&paid);
    let answer = crate::cost::paid_by(payer, page(&api, json!({"limit_per_page": 3}))).await;
    assert_eq!(versions_in(&answer).len(), 3);
    let questions = stretches_asked(&mut api).len();
    // The read that finds the page, and one to tell what each question brought.
    assert_eq!(paid.0.lock().unwrap().len(), 1 + questions * 2);
}

/// Pages of the ledger's end are the same to everyone: the node is asked once for each of their
/// transactions, and only for the new ones when the ledger moves.
#[tokio::test]
async fn what_the_node_gave_is_not_asked_for_again() {
    let (rows, ledger, first) = super::bounded::heavy(20, 0, 100);
    let mut api = api(&rows, ledger);
    let newest = json!({"limit_per_page": 12});
    let before = page(&api, newest.clone()).await;
    assert_eq!(versions_in(&before).len(), 12);
    assert_eq!(stretches_asked(&mut api), [(first + 8, 4), (first + 12, 8)]);
    assert_eq!(page(&api, newest).await["items"], before["items"]);
    assert_eq!(stretches_asked(&mut api), []);
    let whole = page(&api, json!({})).await;
    assert_eq!(versions_in(&whole).len(), 20);
    assert_eq!(stretches_asked(&mut api), [(first, 8)]);
    assert_eq!(
        whole["items"].as_array().unwrap()[..12],
        before["items"].as_array().unwrap()[..]
    );
    // Asked to say more of them, the node is asked again.
    page(&api, json!({"opt_ins": {"balance_changes": true}})).await;
    assert_eq!(stretches_asked(&mut api).len(), 3);
}
