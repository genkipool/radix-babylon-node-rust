#![allow(clippy::unwrap_used, reason = "tests")]

use serde_json::json;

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
