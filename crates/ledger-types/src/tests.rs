use radix_common::crypto::{Hash, blake2b_256_hash};

use super::*;

fn leaf(n: u8) -> Hash {
    Hash([n; Hash::LENGTH])
}

fn merge(a: &Hash, b: &Hash) -> Hash {
    blake2b_256_hash([&a.0[..], &b.0[..]].concat())
}

#[test]
fn the_merkle_root_pads_with_zero_and_keeps_a_lone_leaf() {
    let zero = Hash([0; Hash::LENGTH]);
    assert_eq!(merkle_root(&[]), zero);
    assert_eq!(merkle_root(&[leaf(1)]), leaf(1));
    assert_eq!(merkle_root(&[leaf(1), leaf(2)]), merge(&leaf(1), &leaf(2)));
    let three = merge(&merge(&leaf(1), &leaf(2)), &merge(&leaf(3), &zero));
    assert_eq!(merkle_root(&[leaf(1), leaf(2), leaf(3)]), three);
    let five = merge(
        &merge(&merge(&leaf(1), &leaf(2)), &merge(&leaf(3), &leaf(4))),
        // A missing right sibling is the zero hash at every level, not a hash of zeros.
        &merge(&merge(&leaf(5), &zero), &zero),
    );
    assert_eq!(
        merkle_root(&[leaf(1), leaf(2), leaf(3), leaf(4), leaf(5)]),
        five
    );
}

#[test]
fn garbage_is_not_a_receipt_or_identifiers() {
    assert!(matches!(
        decode_receipt(&[0x5c, 0x22, 0x07]),
        Err(DecodeError::Receipt(_))
    ));
    assert!(matches!(
        decode_identifiers(b"nope"),
        Err(DecodeError::Identifiers(_))
    ));
}

/// Every transaction of a page saved from a node (`RADIXD_N10A_PAGE`, `RADIXD_N10A_FROM`):
/// receipts and identifiers decode, re-encode to the same bytes, and the summary is printed.
#[test]
#[ignore = "needs a page saved from a node"]
fn a_real_page_decodes_and_reencodes_byte_for_byte() {
    let path = std::env::var("RADIXD_N10A_PAGE").unwrap_or_default();
    let from: u64 = std::env::var("RADIXD_N10A_FROM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let body = std::fs::read(&path).unwrap_or_default();
    let page = radixd_ledger_source::parse_page(&body, from, 1000, 1 << 30).unwrap();
    let started = std::time::Instant::now();
    let (mut changes, mut events) = (0, 0);
    for t in &page.transactions {
        let receipt = decode_receipt(&t.receipt).unwrap();
        let again =
            scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt.clone())).unwrap();
        assert_eq!(again, t.receipt, "receipt at {}", t.state_version);
        let ids =
            scrypto_decode::<VersionedCommittedTransactionIdentifiers>(&t.identifiers).unwrap();
        assert_eq!(
            scrypto_encode(&ids).unwrap(),
            t.identifiers,
            "identifiers at {}",
            t.state_version
        );
        changes += receipt
            .state_changes
            .substate_level_changes
            .by_node_id
            .len();
        events += receipt.application_events.len();
        let _ = consensus_receipt_hash(&receipt);
    }
    eprintln!(
        "{} transactions, {changes} changed nodes, {events} events, decoded and hashed in {:.1} ms",
        page.transactions.len(),
        started.elapsed().as_secs_f64() * 1e3
    );
}
