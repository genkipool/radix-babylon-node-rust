//! The ids vaults hold: each vault's apart, and those their receipt does not order.
use super::*;
use std::collections::BTreeMap;

use super::markers::{node_with, pages};
use radixd_index_store::{Rows, nf_entry_value, node_entry_key};
use radixd_state_seed::seed_totals;

#[test]
fn ids_the_receipt_does_not_name_leave_the_tie_unordered_and_each_vault_keeps_its_own() {
    // #8 is in the main vault since 2, though that receipt names only #1 and #6; #5 is in
    // another vault, which names no resource.
    let main = node(EntityType::InternalNonFungibleVault, 8);
    let bare = node(EntityType::InternalNonFungibleVault, 20);
    let held = |vault: &NodeId, n: u64| {
        let id = id_key(n);
        let sort = [&hash(&id).0[..20], &id[..]].concat();
        (db_key(vault, 65, &sort), unit())
    };
    let (_dir, store, report) = seeded_with(&[held(&main, 8), held(&bare, 5)]);
    // Oldest first.
    let ids = |vault: &NodeId| -> Vec<Vec<u8>> {
        let rows = store.scan_prefix(Table::NfOrder, vault.as_bytes()).unwrap();
        rows.iter()
            .map(|(_, value)| {
                let (held, id) = radixd_index_store::decode_nf_order_value(value).unwrap();
                assert!(held);
                id.to_vec()
            })
            .collect()
    };
    assert_eq!(ids(&main), [1, 6, 8].map(id_key));
    assert_eq!(ids(&bare), [id_key(5)]);
    assert_eq!(
        (
            report.nf_ids,
            report.totals.vault_ids,
            report.nf_ids_without_resource
        ),
        (4, 2, 1)
    );
}

/// Mainnet's genesis, twice over: every id of the second round enters its vault again. Each keeps
/// its first entry, whether the vault holds it at the end (as the state says) or not.
#[test]
fn an_id_that_came_back_keeps_its_first_entry() {
    let once = pages(&radixd_testdata::mainnet("genesis-1"));
    let numbered = (1..).zip(once.clone().into_iter().chain(once));
    let txs: Vec<_> = numbered
        .map(|(version, mut transaction)| {
            transaction.state_version = version;
            transaction
        })
        .collect();
    let (mut first, mut last) = (BTreeMap::new(), BTreeMap::new());
    for t in &txs {
        let receipt = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
        let changes = radixd_ingest::vault_id_changes(&receipt).unwrap();
        for (place, change) in (0..).zip(changes.into_iter().filter(|c| c.deposited)) {
            let entry = node_entry_key(change.vault.as_bytes(), &change.key);
            last.insert(entry.clone(), t.state_version);
            first.entry(entry).or_insert((t.state_version, place));
        }
    }
    assert_eq!(first.len(), 245);
    assert!(first.iter().all(|(entry, (seen, _))| *seen < last[entry]));
    // One in three has left; the state tells the others by their last entry.
    let held: BTreeMap<_, _> = (0..)
        .zip(&last)
        .map(|(n, (entry, _))| (entry, n % 3 != 0))
        .collect();
    let state: Vec<_> = (last.iter().filter(|(entry, _)| held[entry]))
        .map(|(entry, last)| {
            let value = nf_entry_value(*last, 0x8000_0000, true);
            (Table::NfEntry, entry.clone(), value)
        })
        .collect();
    let expected: Vec<_> = (first.iter())
        .map(|(entry, (version, place))| {
            let value = nf_entry_value(*version, *place, held[entry]);
            (entry.clone(), value)
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &txs, &[]);
    for threads in [1, 3] {
        let index = dir.path().join(format!("index-{threads}"));
        let store = Store::open(&index, false).unwrap();
        store.seed(&state).unwrap();
        let done = seed_totals(&node, &store, txs.len() as u64, threads).unwrap();
        assert!(store.scan_prefix(Table::NfEntry, &[]).unwrap() == expected);
        assert_eq!((done.vault_ids, done.left_vault_ids), (163, 82));
        // In that order, the ones that left too, as the follower keeps them.
        let mut order: Vec<_> = (first.iter())
            .map(|(entry, (version, place))| {
                let (vault, id) = radixd_index_store::decode_node_entry_key(entry).unwrap();
                let key = radixd_index_store::nf_order_key(&vault, *version, *place);
                let value = radixd_index_store::nf_order_value(held[entry], id);
                (key, value)
            })
            .collect();
        order.sort();
        assert!(store.scan_prefix(Table::NfOrder, &[]).unwrap() == order);
    }
}
