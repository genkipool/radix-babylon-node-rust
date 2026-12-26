//! `/state/validators/list` over HTTP: what it lists is tested in `crate::validators`.

use super::*;
use crate::validators::tests::{Rows3, active_set, validator_rows};

const ROUTE: &str = "/state/validators/list";

/// What `requests` answer over the [`index`] fixture with `rows` in it.
fn answers(rows: Rows3, requests: Vec<Value>) -> Vec<(u16, Value)> {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = index(dir.path());
    let mut batch = Batch::new(51, 51);
    for (table, key, value) in rows {
        batch.put(table, key, value);
    }
    store.commit(&batch).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    with_server(store, move |base| {
        for request in requests {
            tx.send(post_to(base, ROUTE, &request)).unwrap();
        }
    });
    rx.into_iter().collect()
}

/// Validators 1 and 2, with an active set.
fn two() -> Rows3 {
    let mut rows = validator_rows(1, 3, 0);
    rows.extend(validator_rows(2, 20, 0));
    rows.push(active_set(3, &[(1, 5.into())]));
    rows
}

#[test]
fn every_validator_is_listed_at_the_ledger_state_asked_for() {
    let asked = vec![
        json!({}),
        json!({"at_ledger_state": {"state_version": 48}}),
        json!({"cursor": "bm8gY3Vyc29y"}),
        json!({"at_ledger_state": {"state_version": 99}}),
    ];
    let answers = answers(two(), asked);
    let listed = |n: usize, version: u64| {
        let (status, body) = &answers[n];
        assert_eq!(*status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], version);
        assert_eq!(body["validators"]["total_count"], 2);
        let items = body["validators"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let first = &items[0];
        assert!(first["address"].as_str().unwrap().starts_with("validator_"));
        assert_eq!(first["active_in_epoch"]["stake"], "5");
        assert!(items[1].get("active_in_epoch").is_none());
    };
    listed(0, 51);
    listed(1, 48);
    for (status, body) in &answers[2..] {
        assert_eq!(*status, 400, "{body}");
    }
}

#[test]
fn what_the_index_does_not_tell_is_refused_or_an_error() {
    let message = |rows, request| {
        let (status, body) = answers(rows, vec![request]).remove(0);
        (status, body.to_string())
    };
    let (status, why) = message(validator_rows(1, 3, 0), json!({}));
    assert_eq!(status, 500, "{why}");
    assert!(why.contains("this index was made without the active validator set"));

    let mut cut = two();
    cut[0].2.pop();
    let (status, why) = message(cut, json!({}));
    assert_eq!(status, 500, "{why}");
    assert!(why.contains("the index does not read"), "{why}");

    // Its last vault was written at 49, and the balance before that is not kept.
    let mut late = validator_rows(1, 46, 0);
    late.push(active_set(3, &[(1, 5.into())]));
    let (status, why) = message(late, json!({"at_ledger_state": {"state_version": 48}}));
    assert_eq!(status, 400, "{why}");
}
