#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::crypto::hash;
use radix_common::prelude::{EntityType, scrypto_encode};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::*;

/// Every entity's schemas in `receipt`, each with the order its receipt gives.
fn stored(receipt: &LedgerTransactionReceipt) -> BTreeMap<NodeId, Vec<SchemaHashBytes>> {
    let mut out: BTreeMap<NodeId, Vec<SchemaHashBytes>> = BTreeMap::new();
    for (node, hash, _) in schema_writes(receipt) {
        out.entry(node).or_default().push(hash.0.0);
    }
    out
}

/// As the node keeps them: by the hash of their keys.
fn as_kept(mut hashes: Vec<SchemaHashBytes>) -> Vec<SchemaHashBytes> {
    hashes.sort_by_key(|h| hash(scrypto_encode(h).unwrap()).0);
    hashes
}

/// In `file`, a page of real mainnet transactions starting at `from`: the order with the receipt, and the one
/// given without it, are both the receipt's. Gives how many entities stored several at once,
/// and how many of those are the engine's packages.
fn orders_match_the_receipts(file: &str, from: u64) -> (usize, usize) {
    let body = radixd_testdata::read(radixd_testdata::mainnet(file)).unwrap();
    let page = radixd_ledger_source::parse_page(&body, from, 1000, 1 << 30).unwrap();
    let (mut tied, mut native) = (0, 0);
    for t in &page.transactions {
        let receipt = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
        for (node, order) in stored(&receipt) {
            if order.len() < 2 {
                continue;
            }
            tied += 1;
            native += usize::from(NATIVE_PACKAGES.iter().any(|p| p.as_node_id() == &node));
            let at = t.state_version;
            let expected = rows_in_order(&node, at, &order);
            let kept = as_kept(order);
            let with = order_rows(&node, at, kept.clone(), Some(&receipt));
            assert_eq!(with, (expected.clone(), Dated::Confirmed), "{node:?}");
            let without = order_rows(&node, at, kept, None);
            assert_eq!(without, (expected, Dated::Unverifiable), "{node:?}");
        }
    }
    (tied, native)
}

#[test]
fn genesis_schemas_are_ordered_as_their_receipts_list_them_with_or_without_one() {
    let (tied, native) = orders_match_the_receipts("genesis-1", 1);
    eprintln!("genesis: {tied} entities with several schemas, {native} the engine's");
    assert!(native > 0);
}

#[test]
fn a_published_package_s_schemas_are_ordered_as_its_receipt_lists_them_with_or_without_one() {
    for (file, from) in [("schemas-0", 958), ("schemas-1", 42_672_513)] {
        assert_eq!(orders_match_the_receipts(file, from), (1, 0), "{file}");
    }
}

#[test]
fn schemas_a_receipt_does_not_name_follow_those_it_does() {
    let owner = radixd_ledger_types::test_support::test_node(EntityType::GlobalPackage, 4);
    let receipt = radixd_ledger_types::test_support::receipt_with([]);
    let hashes = vec![[2; 32], [1; 32]];
    let (rows, dated) = order_rows(&owner, 7, hashes.clone(), Some(&receipt));
    assert_eq!(dated, Dated::Unconfirmed(2));
    assert_eq!(rows, rows_in_order(&owner, 7, &hashes));
}
