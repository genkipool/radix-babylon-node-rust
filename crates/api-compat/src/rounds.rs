//! What the node's transactions tell of rounds, as its Core API writes them.

use radixd_ledger_types::RoundInfo;
use serde_json::Value;

/// The last round that some of the node's transactions, one after another, start.
pub(crate) fn last_round_in(transactions: &[Value]) -> Option<RoundInfo> {
    transactions.iter().rev().find_map(|transaction| {
        let update = &transaction["ledger_transaction"]["round_update_transaction"];
        Some(RoundInfo {
            epoch: update["epoch"].as_u64()?,
            round: update["round_in_epoch"].as_u64()?,
            proposer_timestamp_ms: update["proposer_timestamp"]["unix_timestamp_ms"].as_i64()?,
        })
    })
}

/// Whether one of the node's transactions is of the genesis, which is in no round.
pub(crate) fn is_genesis(transaction: &Value) -> bool {
    transaction["ledger_transaction"]["type"] == "Genesis"
}

/// Where the genesis leaves the ledger, from the substates its first transactions create.
pub(crate) fn genesis_round_in(transactions: &[Value]) -> Option<RoundInfo> {
    let created = |of: &str| {
        transactions.iter().find_map(|transaction| {
            let created = &transaction["receipt"]["state_updates"]["created_substates"];
            let mut created = created.as_array()?.iter();
            let one = created.find(|one| one["substate_id"]["substate_type"] == of)?;
            Some(&one["value"]["substate_data"]["value"])
        })
    };
    let state = created("ConsensusManagerFieldState")?;
    let time = created("ConsensusManagerFieldCurrentTime")?;
    Some(RoundInfo {
        epoch: state["epoch"].as_u64()?,
        round: state["round"].as_u64()?,
        proposer_timestamp_ms: time["proposer_timestamp"]["unix_timestamp_ms"].as_i64()?,
    })
}

#[cfg(test)]
#[path = "rounds_tests.rs"]
mod tests;
