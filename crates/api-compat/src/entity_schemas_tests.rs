#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "test")]

use radix_common::prelude::{IndexMap, PartitionNumber, SubstateKey};
use radixd_index_store::Store;
use radixd_ingest::{Ancestry, SCHEMAS_PARTITION};
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction, decode_receipt};

use super::{NodeId, schemas_page};

/// What a transaction wrote in a node, by partition.
type NodeChanges = IndexMap<PartitionNumber, IndexMap<SubstateKey, SubstateChangeAction>>;

/// What the package published at `version` of mainnet (corpus file `name`) wrote in its schema
/// partition.
fn published(name: &str, version: u64) -> (NodeId, NodeChanges) {
    let body = radixd_testdata::read(radixd_testdata::mainnet(name)).unwrap();
    let page = radixd_ledger_source::parse_page(&body, version, 1, 1 << 30).unwrap();
    let receipt = decode_receipt(&page.transactions[0].receipt).unwrap();
    let mut nodes = receipt.state_changes.substate_level_changes.by_node_id;
    for partitions in nodes.values_mut() {
        partitions.retain(|partition, _| partition.0 == SCHEMAS_PARTITION);
    }
    nodes.retain(|_, partitions| !partitions.is_empty());
    assert_eq!(nodes.len(), 1);
    nodes.into_iter().next().unwrap()
}

fn receipt(nodes: &[(NodeId, NodeChanges)]) -> LedgerTransactionReceipt {
    let mut receipt = radixd_ledger_types::test_support::receipt_with([]);
    let changes = &mut receipt.state_changes.substate_level_changes;
    changes.by_node_id.extend(nodes.iter().cloned());
    receipt
}

/// The hashes' first bytes of the page of `package`'s schemas at `at`; `None` for no page.
fn listed(store: &Store, package: &NodeId, at: u64, page: (i32, i32)) -> Option<Vec<String>> {
    let cut = schemas_page(&store.view(), package, at, page).unwrap();
    let hashes = |s: super::SchemaItem| s.schema_hash_hex[..8].to_owned();
    cut.map(|(_, _, items)| items.into_iter().map(hashes).collect())
}

/// Two real packages' schemas, stored in one transaction, and then the second's by the first
/// too. The order within a transaction is the one the mainnet Gateway gives for each package
/// (asked 2026-12-26); what is stored later is not listed before.
#[test]
fn schemas_are_listed_as_the_gateway_does_and_none_before_it_is_stored() {
    let (three, three_wrote) = published("schemas-0", 958);
    let (two, two_wrote) = published("schemas-1", 42_672_513);
    let of_three = ["ae219ba6", "749b11bb", "947d6256"];
    let of_two = ["cdd267ce", "a0c37cb8"];

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let receipts = [
        (
            10,
            receipt(&[(three, three_wrote), (two, two_wrote.clone())]),
        ),
        (11, receipt(&[])),
        (12, receipt(&[(three, two_wrote)])),
    ];
    let batch = radixd_indexer::stretch_batch(&receipts, &mut Ancestry::default(), &store);
    store.commit(&batch.unwrap()).unwrap();

    let all = (0, 10);
    for package in [&three, &two] {
        assert_eq!(listed(&store, package, 9, all), None);
    }
    for at in [10, 11] {
        assert_eq!(listed(&store, &three, at, all).unwrap(), of_three);
    }
    let later = [&of_two[..], &of_three].concat();
    assert_eq!(listed(&store, &three, 12, all).unwrap(), later);
    assert_eq!(listed(&store, &two, 12, all).unwrap(), of_two);
    // Pages of them: from the middle, and past the end.
    assert_eq!(listed(&store, &three, 12, (1, 2)).unwrap(), later[1..3]);
    assert_eq!(listed(&store, &three, 12, (5, 2)), None);
}
