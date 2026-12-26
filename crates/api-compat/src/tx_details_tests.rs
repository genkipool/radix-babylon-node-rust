#![allow(clippy::unwrap_used, reason = "tests")]

use super::*;

#[test]
fn the_last_round_of_a_stretch_is_the_one_told() {
    let update = |round: u64| {
        json!({"ledger_transaction": {"type": "RoundUpdate", "round_update_transaction": {
            "epoch": 7, "round_in_epoch": round,
            "proposer_timestamp": {"unix_timestamp_ms": 1000 + round},
        }}})
    };
    let user = json!({"ledger_transaction": {"type": "User"}});
    let transactions = [update(1), update(2), user];
    let round = last_round_in(&transactions).unwrap();
    assert_eq!(
        (round.epoch, round.round, round.proposer_timestamp_ms),
        (7, 2, 1002)
    );
    assert!(last_round_in(&transactions[2..]).is_none());
}

/// A system transaction (no route asks for one yet) has none of what only a user's has.
#[test]
fn a_transaction_that_is_not_a_users_has_no_user_parts() {
    let mut info = Map::new();
    let all = OptIns::of(&json!({"opt_ins": {"raw_hex": true, "manifest_instructions": true}}));
    put_user_parts(&mut info, json!({"type": "RoundUpdate"}), all).unwrap();
    assert!(info.is_empty());
}

/// What the node leaves out counts as none.
#[test]
fn changes_that_are_not_there_are_none() {
    let none = balance_changes(json!({}));
    let listed = |of: &Value, name: &str| of[name].as_array().map(Vec::len);
    let counts = |of: &Value| {
        ["fungible_fee_balance_changes", "fungible_balance_changes"].map(|name| listed(of, name))
    };
    assert_eq!(counts(&none), [Some(0), Some(0)]);
    let some = balance_changes(json!({"fungible_entity_balance_changes": [
        {"entity_address": "a", "fee_balance_changes": [{"type": "FeePayment"}, 5]},
    ]}));
    assert_eq!(counts(&some), [Some(2), Some(0)]);
    let fees = &some["fungible_fee_balance_changes"];
    assert_eq!(
        *fees,
        json!([{"type": "FeePayment", "entity_address": "a"}, 5])
    );
}
