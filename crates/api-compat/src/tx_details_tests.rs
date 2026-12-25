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
    let stream = json!({"transactions": [update(1), update(2), user]});
    let round = last_round_in(&stream).unwrap();
    assert_eq!(
        (round.epoch, round.round, round.proposer_timestamp_ms),
        (7, 2, 1002)
    );
    assert!(last_round_in(&json!({"transactions": [user]})).is_none());
    assert!(last_round_in(&json!({})).is_none());
}

/// A system transaction (no route asks for one yet) has none of what only a user's has.
#[test]
fn a_transaction_that_is_not_a_users_has_no_user_parts() {
    let mut info = Map::new();
    let all = OptIns::of(&json!({"opt_ins": {"raw_hex": true, "manifest_instructions": true}}));
    put_user_parts(&mut info, json!({"type": "RoundUpdate"}), all).unwrap();
    assert!(info.is_empty());
}
