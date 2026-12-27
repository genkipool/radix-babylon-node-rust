#![allow(clippy::unwrap_used, reason = "test")]

use std::sync::{Arc, OnceLock};

use serde_json::value::to_raw_value;
use serde_json::{Value, json};

use super::{Item, KeptTransactions, MOST_GIVEN, MOST_TOLD, Transaction};
use crate::tx_details::{NodeForm, OptIns};

fn of(bytes: usize) -> Arc<Transaction> {
    of_kind("User", bytes)
}

fn of_kind(name: &str, bytes: usize) -> Arc<Transaction> {
    Arc::new(Transaction {
        text: to_raw_value(&"x".repeat(bytes)).unwrap(),
        kind: json!({"ledger_transaction": {"type": name}}),
        round: OnceLock::new(),
    })
}

fn form(opt_ins: Value) -> NodeForm {
    OptIns::of(&json!({"opt_ins": opt_ins})).node_form()
}

fn kept(of: &KeptTransactions, form: NodeForm, versions: std::ops::Range<u64>) -> Vec<bool> {
    let found = of.at(form, versions);
    found.iter().map(Option::is_some).collect()
}

#[test]
fn past_the_most_kept_the_oldest_versions_go_and_the_newest_stay() {
    let plain = form(json!({}));
    let all = KeptTransactions::default();
    let quarter = MOST_GIVEN / 4 - 2048;
    all.keep(
        plain,
        10,
        &[of(quarter), of(quarter), of(quarter), of(quarter)],
    );
    assert_eq!(
        kept(&all, plain, 9..15),
        [false, true, true, true, true, false]
    );
    all.keep(plain, 14, &[of(quarter)]);
    assert_eq!(kept(&all, plain, 10..15), [false, true, true, true, true]);
    // An older one, with no room for it, puts none out.
    all.keep(plain, 5, &[of(quarter)]);
    assert_eq!(kept(&all, plain, 5..6), [false]);
    assert_eq!(kept(&all, plain, 11..15), [true; 4]);
    // The same one again takes no more room.
    for _ in 0..3 {
        all.keep(plain, 14, &[of(quarter)]);
    }
    assert_eq!(kept(&all, plain, 11..15), [true; 4]);
    // One larger than all there is room for is not kept.
    let small = KeptTransactions::default();
    small.keep(plain, 1, &[of(MOST_GIVEN)]);
    assert_eq!(kept(&small, plain, 1..2), [false]);
    assert_eq!(super::locked(&small.given).others.size, 0);
}

#[test]
fn a_transaction_is_kept_for_what_the_node_was_asked_to_say_of_it() {
    let (plain, changes) = (form(json!({})), form(json!({"balance_changes": true})));
    let all = KeptTransactions::default();
    all.keep(plain, 7, &[of(1)]);
    assert_eq!(kept(&all, plain, 7..8), [true]);
    assert_eq!(kept(&all, changes, 7..8), [false]);
    // What the node is not asked for makes no difference.
    assert_eq!(
        kept(&all, form(json!({"receipt_events": true})), 7..8),
        [true]
    );
    for other in ["manifest_instructions", "receipt_state_changes"] {
        assert_ne!(form(json!({other: true})), plain);
    }
}

#[test]
fn what_was_told_is_kept_for_what_was_asked_and_the_newest_stay() {
    let asked = |opt_ins: Value| OptIns::of(&json!({"opt_ins": opt_ins}));
    let (plain, events) = (asked(json!({})), asked(json!({"receipt_events": true})));
    let all = KeptTransactions::default();
    let item = |bytes: usize| Item::new(to_raw_value(&"x".repeat(bytes)).unwrap());
    all.keep_told(plain, 7, &of(1), &item(3));
    assert_eq!(all.told(plain, 7).unwrap().text(), "\"xxx\"");
    assert!(all.told(events, 7).is_none() && all.told(plain, 8).is_none());
    all.keep_told(plain, 8, &of(1), &item(MOST_TOLD - 2048));
    assert!(all.told(plain, 7).is_none() && all.told(plain, 8).is_some());
}

#[test]
fn however_many_starts_of_rounds_are_read_the_users_transactions_stay_and_the_other_way() {
    let (plain, asked) = (form(json!({})), OptIns::of(&json!({})));
    let all = KeptTransactions::default();
    let item = |bytes: usize| Item::new(to_raw_value(&"x".repeat(bytes)).unwrap());
    // The older of the two, whichever it is, is what would go if they were in one room.
    for (older, newer, first) in [("User", "RoundUpdate", 10), ("RoundUpdate", "User", 20)] {
        let one = of_kind(older, 9);
        all.keep(plain, first, std::slice::from_ref(&one));
        all.keep_told(asked, first, &one, &item(9));
        for version in first + 1..first + 9 {
            let many = of_kind(newer, MOST_GIVEN / 2);
            all.keep(plain, version, std::slice::from_ref(&many));
            all.keep_told(asked, version, &many, &item(MOST_TOLD / 2));
        }
        assert_eq!(
            kept(&all, plain, first..first + 9),
            [true, false, false, false, false, false, false, false, true],
            "{older}"
        );
        assert!(all.told(asked, first).is_some(), "{older}");
        assert!(all.told(asked, first + 1).is_none(), "{older}");
        assert!(all.told(asked, first + 8).is_some(), "{older}");
    }
}
