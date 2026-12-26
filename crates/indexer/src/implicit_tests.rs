#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "tests: a failure is the test failing"
)]

use std::collections::BTreeSet;
use std::sync::Arc;

use radix_common::prelude::{
    ED25519_SIGNATURE_RESOURCE, EntityType, Hash, NodeId, PublicKey, SECP256K1_SIGNATURE_RESOURCE,
    SubstateKey,
};
use radix_transactions::model::{PreparationSettings, RawLedgerTransaction};
use radixd_index_store::{
    IMPLICIT_FROM_GENESIS, Row, Rows as _, StandsFor, Store, Table, decode_implicit_badge,
};
use radixd_ledger_source::Transaction;
use radixd_ledger_types::SubstateChangeAction::Create;
use radixd_ledger_types::test_support::{receipt_with, test_node};
use radixd_ledger_types::{
    LedgerHashes, RoundInfo, TransactionKind, signer_keys, transaction_kind,
};
use serde_json::Value;

use super::implicit_rows;
use crate::subintents::tests::{page, recorded};
use crate::{IndexError, Pipeline, seed_end};

const NOTHING: LedgerHashes = LedgerHashes {
    state_root: Hash([0; 32]),
    transaction_root: Hash([0; 32]),
    receipt_root: Hash([0; 32]),
};

/// The rows and whether they are marked as whole, after `pages` over `store`.
fn after(store: &Arc<Store>, pages: &[&[Transaction]]) -> (Vec<Row>, bool) {
    let mut pipeline = Pipeline::resume(store.clone(), 16).unwrap();
    for page in pages {
        assert_eq!(pipeline.take_page(page).unwrap().written, page.len());
    }
    let marked = store.lookup(Table::Checkpoint, IMPLICIT_FROM_GENESIS);
    let rows = store.scan_prefix(Table::ImplicitBadge, &[]).unwrap();
    (rows, marked.unwrap().is_some())
}

fn empty() -> (tempfile::TempDir, Arc<Store>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    (dir, store)
}

/// Mainnet's genesis: the 27 blueprints its Gateway resolves with a version up to 9 (asked
/// 2026-12-26), and none of the entities genesis made.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn genesis_makes_known_its_blueprints_alone() {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let page = radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30).unwrap();
    let (_dir, store) = empty();
    let (rows, marked) = after(&store, &[&page.transactions]);
    assert!(marked);
    let mut found = BTreeSet::new();
    for (_, value) in &rows {
        let (version, StandsFor::Blueprint(_, name)) = decode_implicit_badge(value).unwrap() else {
            panic!("not a blueprint: {value:?}");
        };
        found.insert((version, name));
    }
    let engine = "AuthZone ComponentRoyalty FungibleBucket FungibleProof FungibleResourceManager \
                  FungibleVault Metadata NonFungibleBucket NonFungibleProof \
                  NonFungibleResourceManager NonFungibleVault Package RoleAssignment TestUtils \
                  TransactionProcessor Worktop";
    let native = "AccessController Account ConsensusManager Faucet GenesisHelper Identity \
                  MultiResourcePool OneResourcePool TransactionTracker TwoResourcePool Validator";
    let of = |version, names: &'static str| names.split_whitespace().map(move |n| (version, n));
    assert_eq!(found, of(1, engine).chain(of(2, native)).collect());
    assert_eq!(rows.len(), 27);
}

/// Stokenet's transactions with subintents, as the first of a ledger.
fn signed() -> Vec<Transaction> {
    let mut cases = recorded();
    cases.retain(|case| case["network"] == "stokenet");
    for (case, version) in cases.iter_mut().zip(1_u64..) {
        case["state_version"] = Value::from(version);
    }
    page(&NOTHING, &cases.iter().collect::<Vec<_>>())
}

/// Each signer of `transactions` with the first one it signed.
fn signers(transactions: &[Transaction]) -> BTreeSet<(Vec<u8>, u64)> {
    let mut found: Vec<(Vec<u8>, u64)> = Vec::new();
    for transaction in transactions {
        let Some(TransactionKind::User(user)) = transaction_kind(&transaction.raw) else {
            panic!("not a user's");
        };
        let raw = RawLedgerTransaction::from_vec(transaction.raw.clone());
        let prepared = raw.prepare(&PreparationSettings::latest()).unwrap();
        let hashes = prepared.create_hashes();
        for key in signer_keys(&user, hashes.as_user().unwrap()).unwrap() {
            let key = match key {
                PublicKey::Ed25519(key) => key.0.to_vec(),
                PublicKey::Secp256k1(key) => key.0.to_vec(),
            };
            if !found.iter().any(|(known, _)| *known == key) {
                found.push((key, transaction.state_version));
            }
        }
    }
    found.into_iter().collect()
}

#[test]
fn a_signer_keeps_its_first_version_in_one_page_or_in_many() {
    let page = signed();
    let expected = signers(&page);
    let signatures = expected.len();
    assert!(expected.iter().any(|(_, version)| *version == 1));
    let (_dir, store) = empty();
    let (rows, marked) = after(&store, &[&page]);
    assert!(marked);
    let found: BTreeSet<_> = rows
        .iter()
        .map(|(key, value)| {
            let (version, StandsFor::Whole(signer)) = decode_implicit_badge(value).unwrap() else {
                panic!("not a signer: {value:?}");
            };
            let resource = match signer.len() {
                32 => ED25519_SIGNATURE_RESOURCE,
                _ => SECP256K1_SIGNATURE_RESOURCE,
            };
            assert!(key.starts_with(resource.as_bytes()));
            assert_eq!(key.len(), 30 + 29);
            (signer.to_vec(), version)
        })
        .collect();
    assert_eq!(found, expected);
    assert_eq!(rows.len(), signatures);
    let (_dir, store) = empty();
    let pages: Vec<_> = page.chunks(1).collect();
    assert_eq!(after(&store, &pages), (rows, true));
}

/// An index that starts later would say nobody's of a badge known before it.
#[test]
fn an_index_that_starts_after_genesis_writes_none() {
    let mut cases = recorded();
    cases.retain(|case| case["state_version"] == 391_155);
    let page = page(&NOTHING, &cases.iter().collect::<Vec<_>>());
    let round = RoundInfo {
        epoch: 9,
        round: 4,
        proposer_timestamp_ms: 0,
    };
    let (_dir, store) = empty();
    let start = seed_end(391_154, 391_154, &NOTHING, (391_154, &round)).unwrap();
    store.commit(&start).unwrap();
    assert_eq!(after(&store, &[&page]), (Vec::new(), false));
}

/// What a user's transaction creates can call by itself, and a package's code too; without its
/// hashes, its signatures give no key.
#[test]
fn what_a_user_creates_has_its_own_badges() {
    let transactions = signed();
    let raw = RawLedgerTransaction::from_vec(transactions[0].raw.clone());
    let kind = transaction_kind(raw.as_slice());
    let prepared = raw.prepare(&PreparationSettings::latest()).unwrap();
    let hashes = prepared.create_hashes();
    let created = [EntityType::GlobalAccount, EntityType::GlobalPackage].map(|k| test_node(k, 7));
    let type_info = |node| {
        let new = vec![0x5c, 0x21, 0];
        (node, 0, SubstateKey::Field(0), Create { new })
    };
    let receipt = receipt_with(created.map(type_info));
    let rows = implicit_rows(5, &receipt, kind.as_ref(), hashes.as_user()).unwrap();
    let told = rows
        .iter()
        .map(|(_, value)| decode_implicit_badge(value).unwrap());
    let whole: Vec<_> = told
        .filter_map(|(version, stands_for)| match stands_for {
            StandsFor::Whole(bytes) if bytes.len() == NodeId::LENGTH => Some((version, bytes)),
            _ => None,
        })
        .collect();
    // The account calls; the package calls and is code.
    let [account, package] = created.each_ref().map(|node| (5, node.as_bytes()));
    assert_eq!(whole, [account, package, package]);
    assert_eq!(
        implicit_rows(5, &receipt, kind.as_ref(), None),
        Err(IndexError::Substate(5, "a signature without a key".into()))
    );
}
