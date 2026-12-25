#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::consensus_manager::LeaderProposalHistory;
use radix_transactions::model::{LedgerTransaction, RoundUpdateTransactionV1, TransactionPayload};

use super::{RoundInfo, round_update};

#[test]
fn a_round_update_gives_its_epoch_round_and_timestamp() {
    let tx = LedgerTransaction::RoundUpdateV1(Box::new(RoundUpdateTransactionV1 {
        proposer_timestamp_ms: 1_765_234_567_890,
        epoch: Epoch::of(29_510),
        round: Round::of(582),
        leader_proposal_history: LeaderProposalHistory {
            gap_round_leaders: vec![ValidatorIndex::from(3u8)],
            current_leader: 7,
            is_fallback: false,
        },
    }));
    let raw = tx.to_raw().unwrap();
    let info = round_update(raw.as_slice()).unwrap();
    assert_eq!(
        info,
        RoundInfo {
            epoch: 29_510,
            round: 582,
            proposer_timestamp_ms: 1_765_234_567_890,
        }
    );
    assert_eq!(RoundInfo::from_bytes(&info.to_bytes()), Some(info));
}

#[test]
fn other_transactions_and_junk_give_nothing() {
    let flash = LedgerTransaction::Genesis(Box::new(
        radix_transactions::model::GenesisTransaction::Flash,
    ));
    assert_eq!(round_update(flash.to_raw().unwrap().as_slice()), None);
    // Past the prefix only round updates come; any other transaction sets no round.
    assert_eq!(super::round_info(flash), None);
    assert_eq!(round_update(&[]), None);
    assert_eq!(round_update(&[0x4d, 0x22, 0x02]), None);
    assert_eq!(round_update(&[0u8; 64]), None);
    assert_eq!(RoundInfo::from_bytes(&[0u8; 23]), None);
}

#[test]
fn a_round_update_after_a_long_gap_is_still_read() {
    // 20 000 missed rounds: one leader byte each, far beyond any small-size shortcut.
    let tx = LedgerTransaction::RoundUpdateV1(Box::new(RoundUpdateTransactionV1 {
        proposer_timestamp_ms: 5,
        epoch: Epoch::of(2),
        round: Round::of(20_001),
        leader_proposal_history: LeaderProposalHistory {
            gap_round_leaders: vec![ValidatorIndex::from(1u8); 20_000],
            current_leader: 0,
            is_fallback: true,
        },
    }));
    let raw = tx.to_raw().unwrap();
    assert!(raw.as_slice().len() > 20_000);
    assert_eq!(round_update(raw.as_slice()).map(|r| r.round), Some(20_001));
}
