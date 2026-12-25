use radix_transactions::model::{
    KindedTransactionHashesV1, KindedTransactionHashesV2, LedgerTransactionHashesV1,
};

use super::*;

/// The first page of mainnet's epoch 32816, from version 123 499.
fn page() -> radixd_ledger_source::Page {
    let body = radixd_testdata::read(radixd_testdata::mainnet("tracker-reset-0")).unwrap();
    radixd_ledger_source::parse_page(&body, 123_499, 1000, 1 << 30).unwrap()
}

fn encoded(versions: CommittedTransactionIdentifiersVersions) -> Vec<u8> {
    scrypto_encode(&VersionedCommittedTransactionIdentifiers::from(versions)).unwrap()
}

/// Identifiers stored as V1 (simulated from the node's V2 of a real round update, which only
/// added fields a round update leaves out) read as the node's own V2.
#[test]
fn v1_identifiers_read_as_the_node_s_v2() {
    let p = page();
    let v2 = decode_identifiers(&p.transactions[0].identifiers).unwrap();
    let KindedTransactionHashesV2::RoundUpdateV1 { round_update_hash } =
        v2.transaction_hashes.kinded.clone()
    else {
        panic!("version 123 499 is a round update");
    };
    let v1 = CommittedTransactionIdentifiersV1 {
        transaction_hashes: LedgerTransactionHashesV1 {
            ledger_transaction_hash: v2.transaction_hashes.ledger_transaction_hash,
            kinded: KindedTransactionHashesV1::RoundUpdateV1 { round_update_hash },
        },
        resultant_ledger_hashes: v2.resultant_ledger_hashes,
        proposer_timestamp_ms: v2.proposer_timestamp_ms,
    };
    let bytes = encoded(CommittedTransactionIdentifiersVersions::V1(v1));
    assert_eq!(decode_identifiers(&bytes), Ok(v2));
}

/// A real transaction with one part changed (simulated): bytes that are no transaction, the next
/// transaction's identifiers or receipt, or a transaction root that is not the ledger's. Each is
/// refused and the verifier stays where it was; the real one is then accepted.
#[test]
fn a_real_transaction_with_a_changed_part_is_refused() {
    let p = page();
    let (a, b) = (&p.transactions[0], &p.transactions[1]);
    let (anchor, roots) = super::roots_of(&super::proofs_of("tracker-proofs")[0]);
    let mut v = StreamVerifier::at_epoch_start(anchor, roots);
    let at = a.state_version;
    assert!(matches!(
        v.accept_next(at, b"junk", &a.receipt, &a.identifiers),
        Err(VerifyError::Undecodable { version, .. }) if version == at
    ));
    assert_eq!(
        v.accept_next(at, &a.raw, &a.receipt, &b.identifiers)
            .unwrap_err(),
        VerifyError::TransactionHash { version: at }
    );
    assert_eq!(
        v.accept_next(at, &a.raw, &b.receipt, &a.identifiers)
            .unwrap_err(),
        VerifyError::ReceiptRoot { version: at }
    );
    let mut ids = decode_identifiers(&a.identifiers).unwrap();
    ids.resultant_ledger_hashes.transaction_root = Hash([0; 32]);
    let wrong_root = encoded(CommittedTransactionIdentifiersVersions::V2(ids));
    assert_eq!(
        v.accept_next(at, &a.raw, &a.receipt, &wrong_root)
            .unwrap_err(),
        VerifyError::TransactionRoot { version: at }
    );
    assert_eq!(v.verified_up_to().0, anchor);
    v.accept_next(at, &a.raw, &a.receipt, &a.identifiers)
        .unwrap();
    assert_eq!(v.verified_up_to().0, at);
}
