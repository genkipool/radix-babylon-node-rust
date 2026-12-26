//! Entities' schemas and their order, seeded from the schemas two real mainnet packages stored.
use super::*;
use radixd_index_store::{first_seen_order_key, schema_row_key};
use radixd_ingest::schema_writes;
use radixd_ledger_types::{LedgerTransactionReceipt, decode_receipt};

/// The receipt of the transaction in the corpus file `name`, with only what it wrote in nodes'
/// schema partitions: the rest names vaults and supplies the test's node does not have.
fn published(name: &str, version: u64) -> LedgerTransactionReceipt {
    let body = radixd_testdata::read(radixd_testdata::mainnet(name)).unwrap();
    let page = radixd_ledger_source::parse_page(&body, version, 1, 1 << 30).unwrap();
    let mut receipt = decode_receipt(&page.transactions[0].receipt).unwrap();
    let nodes = &mut receipt.state_changes.substate_level_changes.by_node_id;
    for partitions in nodes.values_mut() {
        partitions.retain(|partition, _| partition.0 == 1);
    }
    nodes.retain(|_, partitions| !partitions.is_empty());
    receipt
}

/// The stored receipt `own`, writing what `other` writes too.
fn with_writes_of(own: &[u8], other: &LedgerTransactionReceipt) -> Vec<u8> {
    let mut receipt = decode_receipt(own).unwrap();
    let nodes = &mut receipt.state_changes.substate_level_changes.by_node_id;
    nodes.extend(
        other
            .state_changes
            .substate_level_changes
            .by_node_id
            .clone(),
    );
    scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap()
}

/// The substates `receipt` wrote in nodes' schema partitions.
fn schema_substates(receipt: &LedgerTransactionReceipt) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        for (key, change) in partitions.get(&PartitionNumber(1)).into_iter().flatten() {
            let (SubstateKey::Map(key), SubstateChangeAction::Create { new }) = (key, change)
            else {
                continue;
            };
            let sort = [&hash(key).0[..20], &key[..]].concat();
            out.push((db_key(node, 1, &sort), new.clone()));
        }
    }
    out
}

/// The order rows the follower writes for `receipt` at `version`, and the schemas'.
fn followed(receipt: &LedgerTransactionReceipt, version: u64) -> [Vec<(Vec<u8>, Vec<u8>)>; 2] {
    let (mut order, mut schemas) = (Vec::new(), Vec::new());
    for (place, (node, hash, schema)) in (0u32..).zip(schema_writes(receipt)) {
        let owner = node.as_bytes();
        order.push((
            first_seen_order_key(owner, version, place, &hash.0.0),
            Vec::new(),
        ));
        schemas.push((schema_row_key(owner, &hash.0.0), schema));
    }
    [order, schemas]
}

#[test]
fn packages_schemas_are_seeded_in_the_order_the_follower_writes() {
    let three = published("schemas-0", 958);
    let two = published("schemas-1", 42_672_513);
    let state = [schema_substates(&three), schema_substates(&two)].concat();
    assert_eq!(state.len(), 5);
    let [mut order, mut schemas] = followed(&three, 2);
    let [more_order, more_schemas] = followed(&two, 2);
    order.extend(more_order);
    schemas.extend(more_schemas);
    order.sort();
    schemas.sort();

    // Every schema is written at version 2, whose receipt is pruned, names none of them, or
    // names the first package's as its real one does: the same order each time.
    for (pruned_below, receipt, ties) in [
        (3, None, (0, 5)),
        (0, None, (0, 5)),
        (0, Some(&three), (3, 2)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let history = History {
            pruned_below,
            ..History::default()
        };
        let path = dir.path().join("node");
        let (db, _) = write_node_full(&path, Some(3), false, &state, &history);
        if let Some(receipt) = receipt {
            let receipts = db.cf_handle(RECEIPTS).unwrap();
            let version = 2u64.to_be_bytes();
            let own = db.get_cf(receipts, version).unwrap().unwrap();
            db.put_cf(receipts, version, with_writes_of(&own, receipt))
                .unwrap();
            db.flush_cf(receipts).unwrap();
        }
        let (store, report) = seed_both_ways(dir.path(), 0);
        assert_eq!(
            store.scan_prefix(Table::SchemaOrder, &[]),
            Ok(order.clone())
        );
        assert_eq!(store.scan_prefix(Table::Schema, &[]), Ok(schemas.clone()));
        assert_eq!(report.schemas, 5);
        let counted = (report.schema_ties_ordered, report.schema_ties_unverifiable);
        assert_eq!(counted, ties);
    }
}
