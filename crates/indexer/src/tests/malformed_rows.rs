//! Rows the index holds but cannot read stop the stretch at the transaction that needed them.
//! Simulated rows: a real index never holds them, so no recorded data shows this case.
use super::*;

/// The error of indexing `receipt` at version 20 over an index holding `row` in `table`.
fn stopped_by(table: Table, key: Vec<u8>, receipt: LedgerTransactionReceipt) -> IndexError {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut seed = Batch::new(1, 1);
    // Three bytes: neither a count (8) nor an entry.
    seed.put(table, key, vec![1, 2, 3]);
    store.commit(&seed).unwrap();
    stretch_batch(&[(20, receipt)], &mut Ancestry::default(), &store).unwrap_err()
}

#[test]
fn a_count_or_entry_row_of_the_wrong_size_stops_the_stretch() {
    #![allow(clippy::unwrap_used, reason = "test")]
    use radixd_ledger_types::SubstateChangeAction::{Create, Update};
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let order_key = [resource.as_bytes(), &10u64.to_be_bytes()[..], &[0; 4]].concat();
    assert_eq!(
        stopped_by(Table::NfMintOrder, order_key, mint(resource, &[1])),
        IndexError::Store(20, "malformed NfMintOrder row".into())
    );
    let kv = node(EntityType::InternalKeyValueStore, 3);
    let count_key = [kv.as_bytes(), &10u64.to_be_bytes()[..]].concat();
    let write = kv_receipt(vec![(
        kv,
        1,
        Create {
            new: kv_entry(Some(1)),
        },
    )]);
    assert_eq!(
        stopped_by(Table::KvCount, count_key, write),
        IndexError::Store(20, "malformed KvCount row".into())
    );
    let vault = node(EntityType::InternalNonFungibleVault, 4);
    let id = scrypto_encode(&NonFungibleLocalId::integer(7)).unwrap();
    let entry_key = [vault.as_bytes(), &id[..]].concat();
    assert_eq!(
        stopped_by(Table::NfEntry, entry_key, ids(vault, &[(7, true)])),
        IndexError::Store(20, "malformed NfEntry row".into())
    );
    // A balance change asks whether its vault belongs to an account locker.
    let vault = node(EntityType::InternalFungibleVault, 5);
    let (new, previous) = (balance_field(2.into()), balance_field(1.into()));
    let changed = balance(vault, Update { new, previous });
    assert_eq!(
        stopped_by(Table::LockerOf, vault.as_bytes().to_vec(), changed),
        IndexError::Store(20, "malformed LockerOf row".into())
    );
}
