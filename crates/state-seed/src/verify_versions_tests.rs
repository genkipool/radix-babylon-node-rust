#![allow(clippy::unwrap_used, reason = "test")]

use radixd_index_store::Rows as _;

use super::*;
use crate::pending::Budget;

/// A row waiting under `key` since its leaf's version, 5.
fn waiting<'s, V: Spill>(
    (store, budget): (&'s Store, &'s Budget),
    tag: PendingTag,
    (key, value): (&[u8], V),
) -> Rewritten<'s, V> {
    let mut pending = Pending::new(store, budget, tag).unwrap();
    pending.insert(key.to_vec(), value).unwrap();
    let out = Chunked::new(store);
    Rewritten { pending, out }
}

/// The receipts come newest first: the first one older than the leaf dates the row, and one at
/// the leaf's version or later, which was already seen not to, does nothing.
#[test]
fn only_a_receipt_older_than_the_leaf_dates_a_row() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let budget = Budget::new(1 << 10);
    let from = (&store, &budget);
    let vault = [7; 30];
    let balance = (&vault[..], (5, [3; 24]));
    let mut balances = Balances(waiting(from, PendingTag::Balance, balance));
    let row = LocationPending(5, (b"resource-and-id".to_vec(), Some(vault)));
    let location = (&b"event"[..], row);
    let mut locations = Locations(waiting(from, PendingTag::Location, location));
    let mut report = SeedReport::default();
    for (version, corrected) in [(6, 0), (5, 0), (4, 1), (3, 1)] {
        balances
            .apply(version, &[NodeId(vault)], &mut report)
            .unwrap();
        locations
            .apply(version, &[b"event".to_vec()], &mut report)
            .unwrap();
        let done = (
            report.balance_versions_corrected,
            report.location_versions_corrected,
        );
        assert_eq!(done, (corrected, corrected), "{version}");
    }
    balances.finish(&mut report).unwrap();
    locations.finish(&mut report).unwrap();
    assert_eq!(report.balance_versions_unverifiable, 0);
    assert_eq!(report.location_versions_unverifiable, 0);
    assert_eq!(
        store.lookup(Table::VaultBalance, &vault).unwrap(),
        Some(vault_balance_value([3; 24], 4))
    );
    assert_eq!(
        store.lookup(Table::NfLocation, b"resource-and-id").unwrap(),
        Some(nf_location_value(4, Some(&vault)))
    );
}
