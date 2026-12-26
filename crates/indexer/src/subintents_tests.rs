#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "tests: a failure is the test failing"
)]

use std::sync::Arc;

use radix_common::crypto::{Hash, IsHash as _};
use radix_common::prelude::scrypto_encode;
use radix_transactions::model::{
    LedgerTransaction, PreparationSettings, RawNotarizedTransaction, TransactionPayload as _,
};
use radix_transactions::prelude::NotarizedTransactionV2;
use radixd_index_store::{Rows as _, Store, Table, decode_subintent};
use radixd_ledger_source::Transaction;
use radixd_ledger_types::test_support::empty_receipt;
use radixd_ledger_types::{
    CommittedTransactionIdentifiersV2, EpochAccumulator, LedgerHashes, LedgerTransactionOutcome,
    RoundInfo, VersionedCommittedTransactionIdentifiers, VersionedLedgerTransactionReceipt,
    consensus_receipt_hash,
};
use serde_json::Value;

use crate::{Pipeline, seed_end};

/// A subintent's hash, and the version and intent that finalized it.
type Finalized = (Vec<u8>, (u64, [u8; 32]));

const BEFORE: LedgerHashes = LedgerHashes {
    state_root: Hash([1; 32]),
    transaction_root: Hash([2; 32]),
    receipt_root: Hash([3; 32]),
};

/// Transactions with subintents as both Gateways gave them (recorded 2026-12-05): their bytes,
/// how they ended, and the hashes the Gateway names their intent and subintents by.
pub(crate) fn recorded() -> Vec<Value> {
    serde_json::from_str(include_str!("subintents_from_ledger.json")).unwrap()
}

fn bytes(hex: &Value) -> Vec<u8> {
    hex::decode(hex.as_str().unwrap()).unwrap()
}

/// `cases` (of consecutive versions) as a node would serve them right after an epoch's end, which
/// left `before`: their real bytes, and a receipt that holds how each ended and changes nothing.
pub(crate) fn page(before: &LedgerHashes, cases: &[&Value]) -> Vec<Transaction> {
    let mut receipts = EpochAccumulator::new(before.receipt_root);
    let mut transactions = EpochAccumulator::new(before.transaction_root);
    let one = |case: &&Value| {
        let raw = RawNotarizedTransaction::from_vec(bytes(&case["raw_hex"]));
        let user = NotarizedTransactionV2::from_raw(&raw).unwrap();
        let raw = LedgerTransaction::UserV2(Box::new(user)).to_raw().unwrap();
        let prepared = raw.prepare(&PreparationSettings::latest()).unwrap();
        let transaction_hashes = prepared.create_hashes();
        let mut receipt = empty_receipt();
        if case["status"] == "CommittedFailure" {
            receipt.outcome = LedgerTransactionOutcome::Failure;
        }
        let ledger_hash = *transaction_hashes.ledger_transaction_hash.as_hash();
        let identifiers = CommittedTransactionIdentifiersV2 {
            transaction_hashes,
            resultant_ledger_hashes: LedgerHashes {
                state_root: before.state_root,
                transaction_root: transactions.add_leaf(ledger_hash),
                receipt_root: receipts.add_leaf(consensus_receipt_hash(&receipt)),
            },
            proposer_timestamp_ms: 0,
        };
        Transaction {
            state_version: case["state_version"].as_u64().unwrap(),
            raw: raw.to_vec(),
            receipt: scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap(),
            identifiers: scrypto_encode(&VersionedCommittedTransactionIdentifiers::from(
                identifiers,
            ))
            .unwrap(),
        }
    };
    cases.iter().map(one).collect()
}

/// The `subintent` rows an index that stood right before `cases` holds after following them.
fn followed(cases: &[&Value]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let page = page(&BEFORE, cases);
    let before = page[0].state_version - 1;
    let round = RoundInfo {
        epoch: 9,
        round: 4,
        proposer_timestamp_ms: 0,
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let start = seed_end(before, before, &BEFORE, (before, &round)).unwrap();
    store.commit(&start).unwrap();
    let mut pipeline = Pipeline::resume(store.clone(), 16).unwrap();
    assert_eq!(pipeline.take_page(&page).unwrap().written, page.len());
    store.scan_prefix(Table::Subintent, &[]).unwrap()
}

/// What the Gateway says `case` finalizes: each of its subintents, at its version by its intent.
fn finalized(case: &Value) -> Vec<Finalized> {
    let version = case["state_version"].as_u64().unwrap();
    let intent = bytes(&case["intent"]).try_into().unwrap();
    let mut rows: Vec<_> = case["subintents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|subintent| (bytes(subintent), (version, intent)))
        .collect();
    rows.sort();
    rows
}

fn decoded(rows: Vec<(Vec<u8>, Vec<u8>)>) -> Vec<Finalized> {
    rows.into_iter()
        .map(|(key, value)| (key, decode_subintent(&value).unwrap()))
        .collect()
}

#[test]
fn a_transaction_that_succeeds_finalizes_all_its_subintents_nested_ones_too() {
    let cases = recorded();
    let mut most = 0;
    for case in cases.iter().filter(|c| c["status"] == "CommittedSuccess") {
        let want = finalized(case);
        most = most.max(want.len());
        assert_eq!(decoded(followed(&[case])), want);
    }
    assert_eq!(most, 3);
}

/// Stokenet's 391154 failed, and 391155 committed the same subintent.
#[test]
fn one_that_fails_finalizes_none_and_the_next_may_commit_its_subintent() {
    let cases = recorded();
    let at = |version: u64| {
        let found = cases.iter().find(|c| c["state_version"] == version);
        found.unwrap()
    };
    let (failed, committed) = (at(391_154), at(391_155));
    assert_eq!(failed["subintents"], committed["subintents"]);
    assert_eq!(followed(&[failed]), []);
    assert_eq!(
        decoded(followed(&[failed, committed])),
        finalized(committed)
    );
}
