#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::consensus_manager::LeaderProposalHistory;
use radix_transactions::model::{
    FlashTransactionV1, GenesisTransaction, LedgerTransaction, RawNotarizedTransaction,
    RoundUpdateTransactionV1, TransactionPayload as _, UserTransaction,
};

use super::{TransactionKind, transaction_kind};

fn kind(transaction: &LedgerTransaction) -> Option<TransactionKind> {
    transaction_kind(transaction.to_raw().unwrap().as_slice())
}

#[test]
fn consensus_and_the_ledger_itself_are_told_apart() {
    let round = LedgerTransaction::RoundUpdateV1(Box::new(RoundUpdateTransactionV1 {
        proposer_timestamp_ms: 1,
        epoch: Epoch::of(2),
        round: Round::of(3),
        leader_proposal_history: LeaderProposalHistory {
            gap_round_leaders: Vec::new(),
            current_leader: 0,
            is_fallback: false,
        },
    }));
    assert_eq!(kind(&round), Some(TransactionKind::RoundUpdate));
    let genesis = LedgerTransaction::Genesis(Box::new(GenesisTransaction::Flash));
    assert_eq!(kind(&genesis), Some(TransactionKind::System));
    let flash = LedgerTransaction::FlashV1(Box::new(FlashTransactionV1 {
        name: "an update".into(),
        state_updates: StateUpdates::default(),
    }));
    assert_eq!(kind(&flash), Some(TransactionKind::System));
    assert_eq!(transaction_kind(&[0x4d, 0x22, 0x02]), None);
}

/// Real transactions of both versions, as the mainnet and Stokenet Gateways gave them.
#[test]
fn a_users_transaction_comes_back_as_signed() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("user_transactions.json")).unwrap();
    let mut versions = Vec::new();
    for case in &cases {
        let raw = RawNotarizedTransaction::from_vec(hex::decode(case.as_str().unwrap()).unwrap());
        let user = raw.into_typed().unwrap();
        let ledger = match user.clone() {
            UserTransaction::V1(user) => LedgerTransaction::UserV1(Box::new(user)),
            UserTransaction::V2(user) => LedgerTransaction::UserV2(Box::new(user)),
        };
        versions.push(matches!(user, UserTransaction::V2(_)));
        assert_eq!(kind(&ledger), Some(TransactionKind::User(Box::new(user))));
    }
    assert_eq!(versions, [false, true]);
}
