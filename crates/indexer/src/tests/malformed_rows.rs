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

/// A real damaged disk: bytes of the index's file changed under it. `RocksDB`'s checksum refuses
/// the row, and the stretch stops there with its words.
#[test]
fn a_row_the_disk_damaged_stops_the_stretch() {
    #![allow(clippy::unwrap_used, reason = "test")]
    use radixd_ledger_types::SubstateChangeAction::Update;
    let vault = node(EntityType::InternalFungibleVault, 5);
    let dir = tempfile::tempdir().unwrap();
    // All different, so that the file holds them as they are, not compressed.
    let row: Vec<u8> = (100..160).collect();
    let mut seed = Batch::new(1, 1);
    seed.put(Table::LockerOf, vault.as_bytes().to_vec(), row.clone());
    let store = Store::open(dir.path(), false).unwrap();
    store.commit(&seed).unwrap();
    drop(store);
    // Opened again, it writes what its log held to a file of its own.
    drop(Store::open(dir.path(), false).unwrap());
    let mut damaged = 0;
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let path = file.unwrap().path();
        let mut bytes = std::fs::read(&path).unwrap_or_default();
        let found = bytes.windows(row.len()).position(|w| w == row);
        if let (Some(at), Some("sst")) = (found, path.extension().and_then(|e| e.to_str())) {
            bytes[at] ^= 0xff;
            std::fs::write(&path, bytes).unwrap();
            damaged += 1;
        }
    }
    assert_eq!(damaged, 1);
    let store = Store::open(dir.path(), false).unwrap();
    let (new, previous) = (balance_field(2.into()), balance_field(1.into()));
    let changed = balance(vault, Update { new, previous });
    let err = stretch_batch(&[(20, changed)], &mut Ancestry::default(), &store).unwrap_err();
    assert!(
        matches!(&err, IndexError::Store(20, why) if why.contains("Corruption")),
        "{err:?}"
    );
}
