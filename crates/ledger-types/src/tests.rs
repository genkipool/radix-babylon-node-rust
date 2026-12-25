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
fn a_real_page_decodes_and_reencodes_byte_for_byte() {
    let path = radixd_testdata::var_or_mainnet("RADIXD_N10A_PAGE");
    let from: u64 = radixd_testdata::var_or_mainnet("RADIXD_N10A_FROM")
        .parse()
        .unwrap_or(1);
    let body = radixd_testdata::read(&path).unwrap_or_default();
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

#[test]
fn the_accumulator_root_is_the_merkle_root_of_every_leaf_so_far() {
    let leaves: Vec<Hash> = (0..70u8).map(leaf).collect();
    let mut tree = EpochAccumulator::new(leaves[0]);
    assert_eq!(tree.root(), leaves[0]);
    for n in 2..=leaves.len() {
        assert_eq!(
            tree.add_leaf(leaves[n - 1]),
            merkle_root(&leaves[..n]),
            "{n} leaves"
        );
        assert_eq!(tree.root(), merkle_root(&leaves[..n]));
    }
}

#[test]
fn a_verifier_refuses_out_of_order_and_undecodable_input_and_stays_put() {
    let mut v = StreamVerifier::from_pre_genesis();
    assert_eq!(
        v.accept_next(2, b"", b"", b"").unwrap_err(),
        VerifyError::OutOfOrder {
            expected: 1,
            got: 2
        }
    );
    assert!(matches!(
        v.accept_next(1, b"", b"", b"nope"),
        Err(VerifyError::Undecodable { version: 1, .. })
    ));
    assert_eq!(v.verified_up_to().0, 0);
}

/// Pages saved from a node, in order from version 1 (`RADIXD_N10A_PAGES`, paths separated by
/// commas; without it the corpus' first page from genesis): every transaction verified against
/// the roots, from the pre-genesis state.
/// Real identifiers of the first genesis transaction with a receipt that is not SBOR
/// (simulated): refused before anything is hashed, and the verifier stays put.
#[test]
fn a_real_transaction_with_an_undecodable_receipt_is_refused() {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let page = radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30).unwrap();
    let t = &page.transactions[0];
    let mut v = StreamVerifier::from_pre_genesis();
    assert!(matches!(
        v.accept_next(1, &t.raw, b"nope", &t.identifiers),
        Err(VerifyError::Undecodable { version: 1, .. })
    ));
    assert_eq!(v.verified_up_to().0, 0);
}

#[test]
fn real_pages_from_genesis_verify() {
    let pages = radixd_testdata::var_or("RADIXD_N10A_PAGES", || {
        radixd_testdata::mainnet("genesis-1")
    });
    let mut v = StreamVerifier::from_pre_genesis();
    let started = std::time::Instant::now();
    let (mut n, mut epochs) = (0u64, 0u64);
    for path in pages.split(',') {
        let body = radixd_testdata::read(path).unwrap_or_default();
        let page = radixd_ledger_source::parse_page(&body, v.verified_up_to().0 + 1, 1000, 1 << 30)
            .unwrap();
        for t in &page.transactions {
            let ok = v
                .accept_next(t.state_version, &t.raw, &t.receipt, &t.identifiers)
                .unwrap();
            n += 1;
            epochs += u64::from(ok.epoch_change);
        }
    }
    let (last, roots) = v.verified_up_to();
    eprintln!(
        "{n} transactions verified up to {last} ({epochs} epoch changes) in {:.1} ms; receipt_root {}",
        started.elapsed().as_secs_f64() * 1e3,
        roots.receipt_root
    );
}

fn roots_of(text: &str) -> (u64, LedgerHashes) {
    let parts: Vec<&str> = text.split(':').collect();
    let h = |s: &str| Hash::from_str(s).unwrap();
    let roots = LedgerHashes {
        state_root: h(parts[1]),
        transaction_root: h(parts[2]),
        receipt_root: h(parts[3]),
    };
    (parts[0].parse().unwrap(), roots)
}

/// The epoch proofs of a corpus file, each as `version:state:transaction:receipt`.
fn proofs_of(name: &str) -> Vec<String> {
    serde_json::from_slice::<serde_json::Value>(
        &radixd_testdata::read(radixd_testdata::mainnet(name)).unwrap(),
    )
    .unwrap()["page"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let h = &p["ledger_header"];
            let x = &h["hashes"];
            format!(
                "{}:{}:{}:{}",
                h["state_version"],
                x["state_tree_hash"].as_str().unwrap(),
                x["transaction_tree_hash"].as_str().unwrap(),
                x["receipt_tree_hash"].as_str().unwrap()
            )
        })
        .collect()
}

/// Verifies `pages` (paths separated by `,`) from the epoch proof `anchor`, and that every proof
/// in `expect` is reached exactly, as an epoch change, and nothing else changes epoch. `each`
/// sees every verified transaction's version and receipt. Gives the versions verified.
fn reach_proofs(
    anchor: &str,
    expect: &[(u64, LedgerHashes)],
    pages: &str,
    mut each: impl FnMut(u64, &[u8]),
) -> u64 {
    assert!(!expect.is_empty());
    let (version, roots) = roots_of(anchor);
    let mut v = StreamVerifier::at_epoch_start(version, roots);
    let mut reached = 0;
    for path in pages.split(',') {
        let body = radixd_testdata::read(path).unwrap_or_default();
        let page = radixd_ledger_source::parse_page(&body, v.verified_up_to().0 + 1, 1000, 1 << 30)
            .unwrap();
        for t in &page.transactions {
            let ok = v
                .accept_next(t.state_version, &t.raw, &t.receipt, &t.identifiers)
                .unwrap();
            each(t.state_version, &t.receipt);
            if let Some((_, want)) = expect.iter().find(|(at, _)| *at == t.state_version) {
                assert!(ok.epoch_change, "{}", t.state_version);
                assert_eq!(&ok.identifiers.resultant_ledger_hashes, want);
                reached += 1;
            } else {
                assert!(
                    !ok.epoch_change,
                    "unexpected epoch change at {}",
                    t.state_version
                );
            }
        }
    }
    assert_eq!(reached, expect.len());
    v.verified_up_to().0 - version
}

/// From an epoch proof's roots (`RADIXD_ANCHOR` = `version:state:transaction:receipt`) through
/// pages saved from a node (`RADIXD_N10A_PAGES`), every later epoch proof listed in
/// `RADIXD_EXPECT` (same form, separated by `;`) must be reached exactly, as an epoch change.
#[test]
fn real_pages_reach_the_next_epoch_proofs() {
    // Without the variables: the corpus' epoch proofs and the pages between them.
    let corpus = proofs_of("epoch-proofs");
    let anchor = radixd_testdata::var_or("RADIXD_ANCHOR", || corpus[0].clone());
    let expect: Vec<(u64, LedgerHashes)> =
        radixd_testdata::var_or("RADIXD_EXPECT", || corpus[1..].join(";"))
            .split(';')
            .map(roots_of)
            .collect();
    let pages = radixd_testdata::var_or("RADIXD_N10A_PAGES", || {
        radixd_testdata::mainnet_series("epoch")
    });
    let started = std::time::Instant::now();
    let n = reach_proofs(&anchor, &expect, &pages, |_, _| {});
    eprintln!(
        "{n} transactions from {anchor} verified, {} signed epoch proofs reached, in {:.1} ms",
        expect.len(),
        started.elapsed().as_secs_f64() * 1e3
    );
}

/// Mainnet's epoch 32816, whole: its last transaction, the change to epoch 32817 (100 epochs
/// after genesis), discards the transaction tracker's oldest partition, the one change the engine
/// makes to a partition as a whole. The epoch's signed proof is reached, so the receipt hash of a
/// partition change is the node's.
#[test]
fn a_real_partition_reset_verifies() {
    let proofs = proofs_of("tracker-proofs");
    let mut resets = Vec::new();
    let n = reach_proofs(
        &proofs[0],
        &[roots_of(&proofs[1])],
        &radixd_testdata::mainnet_series("tracker-reset"),
        |version, receipt| {
            let r = decode_receipt(receipt).unwrap();
            for (node, parts) in &r.state_changes.partition_level_changes.by_node_id {
                resets.extend(parts.keys().map(|p| (version, *node, p.0)));
            }
        },
    );
    assert_eq!(n, 1576);
    assert_eq!(
        resets,
        vec![(125_074, TRANSACTION_TRACKER.into_node_id(), 65)]
    );
}

#[test]
fn the_quorum_is_the_node_s() {
    assert_eq!(quorum(0), 0);
    assert_eq!(quorum(1), 1);
    assert_eq!(quorum(3), 3);
    assert_eq!(quorum(4), 3);
    assert_eq!(quorum(100), 67);
}

/// Epoch proofs saved from `/stream/proofs` (`RADIXD_PROOFS`): each one after the first must be
/// signed by a quorum of the set the one before announced, and a tampered proof must fail.
#[test]
fn real_epoch_proofs_chain_their_signatures() {
    let path = radixd_testdata::var_or_mainnet("RADIXD_PROOFS");
    let page: serde_json::Value =
        serde_json::from_slice(&radixd_testdata::read(path).unwrap_or_default()).unwrap();
    let proofs = page["page"].as_array().unwrap();
    let mut set = announced_set(&proofs[0]).unwrap();
    let started = std::time::Instant::now();
    for p in &proofs[1..] {
        let checked = check_proof(p, &set).unwrap();
        let mut tampered = p.clone();
        tampered["ledger_header"]["round"] = serde_json::json!(checked.epoch);
        assert!(matches!(
            check_proof(&tampered, &set),
            Err(ProofError::BadSignature { .. })
        ));
        set = checked.next.unwrap();
    }
    eprintln!(
        "{} epoch proofs chained, {} validators in the last set, in {:.1} ms",
        proofs.len() - 1,
        set.validators.len(),
        started.elapsed().as_secs_f64() * 1e3
    );
}

#[path = "proof_kinds_tests.rs"]
mod proof_kinds;

#[path = "identifiers_tests.rs"]
mod identifiers;
