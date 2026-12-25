//! The finalized subintents: each with the transaction intent its version's identifiers name.
use super::*;
use radix_transactions::model::{
    NotarizedTransactionHash, SignedTransactionIntentHash, SubintentHash, TransactionIntentHash,
    UserTransactionHashesV2,
};
use radixd_index_store::decode_subintent;

/// The stored identifiers of a user transaction at `version` whose intent is `intent`.
fn user_identifiers(version: u64, intent: [u8; 32]) -> Vec<u8> {
    let user = UserTransactionHashesV2 {
        transaction_intent_hash: TransactionIntentHash(Hash(intent)),
        non_root_subintent_hashes: vec![SubintentHash(Hash([99; 32]))],
        signed_transaction_intent_hash: SignedTransactionIntentHash(Hash([98; 32])),
        notarized_transaction_hash: NotarizedTransactionHash(Hash([97; 32])),
    };
    let ids = CommittedTransactionIdentifiersV2 {
        transaction_hashes: LedgerTransactionHashesV2 {
            ledger_transaction_hash: LedgerTransactionHash(Hash([9; 32])),
            kinded: KindedTransactionHashesV2::User(user),
        },
        resultant_ledger_hashes: roots(u8::try_from(version).unwrap()),
        proposer_timestamp_ms: 0,
    };
    scrypto_encode(&VersionedCommittedTransactionIdentifiers::from(ids)).unwrap()
}

/// A node whose versions 2 and 4 are user transactions, with these finalized subintents (hash,
/// stored version).
fn node_finalizing(dir: &Path, subintents: &[([u8; 32], Vec<u8>)]) -> DB {
    let (db, _) = write_node(&dir.join("node"), Some(3));
    let ids = db.cf_handle(IDENTIFIERS).unwrap();
    for (version, intent) in [(2u64, [20; 32]), (4, [40; 32])] {
        let stored = user_identifiers(version, intent);
        db.put_cf(ids, version.to_be_bytes(), stored).unwrap();
    }
    for (subintent, version) in subintents {
        db.put_cf(db.cf_handle(SUBINTENTS).unwrap(), subintent, version)
            .unwrap();
    }
    db
}

fn at(version: u64) -> Vec<u8> {
    version.to_be_bytes().to_vec()
}

/// The failure of a seed from the node in `dir`.
fn refused(dir: &Path) -> SeedFailure {
    let view = NodeDb::open_secondary(&dir.join("node"), &dir.join("sec")).unwrap();
    let store = Store::open(&dir.join("index"), true).unwrap();
    let failure = seed(&view, &store, 100).unwrap_err();
    assert_eq!(store.cursor(), Ok(None), "not taken for a finished seed");
    failure
}

#[test]
fn each_is_written_with_its_version_and_the_intent_that_committed_it() {
    let dir = tempfile::tempdir().unwrap();
    let node = [([7; 32], at(4)), ([5; 32], at(2)), ([6; 32], at(2))];
    let _db = node_finalizing(dir.path(), &node);
    let (store, report) = seed_both_ways(dir.path(), radixd_state_seed::DEFAULT_REWRITE_SCAN);
    let rows: Vec<_> = store
        .scan_prefix(Table::Subintent, &[])
        .unwrap()
        .into_iter()
        .map(|(key, value)| (key, decode_subintent(&value).unwrap()))
        .collect();
    assert_eq!(
        rows,
        [
            (vec![5; 32], (2, [20; 32])),
            (vec![6; 32], (2, [20; 32])),
            (vec![7; 32], (4, [40; 32])),
        ]
    );
    assert_eq!((report.subintents, report.subintents_unverifiable), (3, 0));
}

#[test]
fn one_whose_transaction_is_pruned_is_counted_and_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let node = [([5; 32], at(1)), ([6; 32], at(4))];
    let db = node_finalizing(dir.path(), &node);
    db.delete_cf(db.cf_handle(IDENTIFIERS).unwrap(), at(1))
        .unwrap();
    let (store, report) = seed_both_ways(dir.path(), radixd_state_seed::DEFAULT_REWRITE_SCAN);
    let rows = store.scan_prefix(Table::Subintent, &[]).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, [6; 32]);
    assert_eq!((report.subintents, report.subintents_unverifiable), (1, 1));
}

#[test]
fn a_version_that_does_not_read_or_is_no_user_transactions_is_refused() {
    for version in [vec![0; 7], at(5)] {
        let dir = tempfile::tempdir().unwrap();
        let _db = node_finalizing(dir.path(), &[([5; 32], version)]);
        let failure = refused(dir.path());
        assert!(
            matches!(&failure, SeedFailure::Rule(SeedError::Subintent(hash)) if *hash == [5; 32]),
            "{failure:?}"
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let db = node_finalizing(dir.path(), &[([5; 32], at(2))]);
    db.put_cf(db.cf_handle(IDENTIFIERS).unwrap(), at(2), [0x5c])
        .unwrap();
    let failure = refused(dir.path());
    assert!(
        matches!(&failure, SeedFailure::Rule(SeedError::Identifiers(what)) if what.starts_with("2: ")),
        "{failure:?}"
    );
}
