//! The ids vaults hold: each vault's apart, and those their receipt does not order.
use super::*;
use radixd_index_store::Rows;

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
            report.nf_id_ties_ordered,
            report.nf_id_ties_unknown,
            report.nf_ids_without_resource
        ),
        (4, 0, 3, 1)
    );
}
