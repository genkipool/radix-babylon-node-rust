#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::EntityType;
use radixd_index_store::{entity_vault_key, parent_value, vault_balance_value};
use radixd_indexer::stretch_batch;
use radixd_ingest::Ancestry;
use radixd_ledger_types::test_support::test_node;

use super::*;
use crate::rules::SeedRow;

const TABLES: [Table; 2] = [Table::Holding, Table::HolderOrder];

/// Mainnet's genesis as the follower indexes it: the seed makes the same rows from its vaults.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn genesis_holders_are_those_the_follower_keeps() {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let page = radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30).unwrap();
    let decoded = page.transactions.iter().map(|t| {
        let receipt = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
        (t.state_version, receipt)
    });
    let receipts: Vec<_> = decoded.collect();
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let batch = stretch_batch(&receipts, &mut Ancestry::default(), &store).unwrap();
    store.commit(&batch).unwrap();
    let followed = TABLES.map(|t| store.scan_prefix(t, &[]).unwrap());
    assert_eq!(followed[0].len(), 4220);
    // What a seed has written before the holders.
    let seeding = tempfile::tempdir().unwrap();
    let seeded = Store::open(seeding.path(), false).unwrap();
    for table in [
        Table::EntityVault,
        Table::VaultBalance,
        Table::Parent,
        Table::GlobalEntity,
    ] {
        let rows = store.scan_prefix(table, &[]).unwrap().into_iter();
        let rows: Vec<_> = rows.map(|(k, v)| (table, k, v)).collect();
        seeded.seed(&rows).unwrap();
    }
    assert_eq!(seed_holders(&seeded).unwrap(), 4220);
    assert_eq!(
        TABLES.map(|t| seeded.scan_prefix(t, &[]).unwrap()),
        followed
    );
    let marked = seeded.lookup(Table::Checkpoint, HOLDERS_KNOWN);
    assert_eq!(marked, Ok(Some(Vec::new())));
}

const RESOURCE: EntityType = EntityType::GlobalFungibleResourceManager;
const VAULT: EntityType = EntityType::InternalFungibleVault;

/// A vault's rows: whose it is (its parent and partition), and how much it holds since when.
fn vault_rows(
    (global, resource, vault): (&NodeId, &NodeId, &NodeId),
    (parent, partition): (&NodeId, u8),
    (amount, updated): (u32, u64),
) -> Vec<SeedRow> {
    let vault = vault.as_bytes();
    let attos = Decimal::from(amount).attos().to_le_bytes();
    vec![
        (
            Table::EntityVault,
            entity_vault_key(global.as_bytes(), resource.as_bytes(), vault),
            Vec::new(),
        ),
        (
            Table::Parent,
            vault.to_vec(),
            parent_value(parent.as_bytes(), partition),
        ),
        (
            Table::VaultBalance,
            vault.to_vec(),
            vault_balance_value(attos, updated),
        ),
    ]
}

/// A component's vaults: two of its own, its royalties, and two of an internal component it
/// keeps in a key-value store, which holds for itself too. One of another resource is empty.
#[test]
fn an_inner_owner_holds_too_and_neither_royalties_nor_nothing_count() {
    let global = test_node(EntityType::GlobalGenericComponent, 1);
    let kv = test_node(EntityType::InternalKeyValueStore, 2);
    let inner = test_node(EntityType::InternalGenericComponent, 3);
    let account = test_node(EntityType::GlobalAccount, 4);
    let package = test_node(EntityType::GlobalPackage, 5);
    let [held, empty] = [6, 7].map(|n| test_node(RESOURCE, n));
    let vault = |n| test_node(VAULT, n);
    let mut rows = vec![
        (
            Table::Parent,
            inner.as_bytes().to_vec(),
            parent_value(kv.as_bytes(), 64),
        ),
        (
            Table::Parent,
            kv.as_bytes().to_vec(),
            parent_value(global.as_bytes(), 64),
        ),
        (
            Table::GlobalEntity,
            global.as_bytes().to_vec(),
            u64_value(9),
        ),
    ];
    let main = (&global, 64);
    // Of the component: 3 + 4 of its own, 10 + 0 of the inner one's, the last written last.
    rows.extend(vault_rows((&global, &held, &vault(10)), main, (3, 20)));
    rows.extend(vault_rows((&global, &held, &vault(11)), main, (4, 12)));
    let within = (&inner, 64);
    rows.extend(vault_rows((&global, &held, &vault(12)), within, (10, 15)));
    rows.extend(vault_rows((&global, &held, &vault(13)), within, (0, 31)));
    let royalties = (&global, 3);
    rows.extend(vault_rows(
        (&global, &held, &vault(14)),
        royalties,
        (50, 40),
    ));
    rows.extend(vault_rows((&global, &empty, &vault(15)), main, (0, 16)));
    // A vault in a key-value store is the store's owner's; an account the index does not date.
    let in_store = test_node(EntityType::InternalKeyValueStore, 16);
    rows.push((
        Table::Parent,
        in_store.as_bytes().to_vec(),
        parent_value(account.as_bytes(), 65),
    ));
    let stored = (&in_store, 64);
    rows.extend(vault_rows((&account, &held, &vault(17)), stored, (17, 8)));
    let of_package = (&package, 64);
    rows.extend(vault_rows(
        (&package, &held, &vault(18)),
        of_package,
        (60, 41),
    ));

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.seed(&rows).unwrap();
    assert_eq!(seed_holders(&store).unwrap(), 3);
    let mut holdings = Vec::new();
    let mut places = vec![(held.as_bytes().to_vec(), u64_value(3))];
    for (holder, amount, updated, created) in
        [(global, 17, 31, 9), (inner, 10, 31, 9), (account, 17, 8, 0)]
    {
        let attos = Decimal::from(amount).attos().to_le_bytes();
        let holding = Holding {
            attos,
            updated,
            created,
        };
        let (holder, resource) = (holder.as_bytes(), held.as_bytes());
        holdings.push((holding_key(holder, resource), holding_value(&holding)));
        let place = holder_order_key(resource, attos, created, holder);
        places.push((place, u64_value(updated)));
    }
    holdings.sort();
    places.sort();
    let kept = TABLES.map(|t| store.scan_prefix(t, &[]).unwrap());
    assert_eq!(kept, [holdings, places]);
}

/// Without a vault's rows, or with one that does not read, there is no telling who holds what:
/// the seed stops, and leaves no mark.
#[test]
fn rows_that_do_not_tell_stop_the_seed() {
    let account = test_node(EntityType::GlobalAccount, 1);
    let kv = test_node(EntityType::InternalKeyValueStore, 2);
    let (resource, vault) = (test_node(RESOURCE, 3), test_node(VAULT, 4));
    let good = vault_rows((&account, &resource, &vault), (&account, 64), (5, 6));
    let without = |table| {
        let rows = good.iter().filter(|row| row.0 != table).cloned();
        rows.collect::<Vec<_>>()
    };
    let with = |table, key: &[u8], value: Vec<u8>| {
        let mut rows = without(table);
        rows.push((table, key.to_vec(), value));
        rows
    };
    let of_vault = |table, value| with(table, vault.as_bytes(), value);
    let unowned_store = parent_value(kv.as_bytes(), 64);
    let holder = |node: &NodeId| SeedError::Holder(*node);
    let short = vec![7; 89];
    for (rows, why) in [
        (without(Table::Parent), holder(&vault)),
        (of_vault(Table::Parent, vec![1]), holder(&vault)),
        (of_vault(Table::Parent, unowned_store), holder(&vault)),
        (without(Table::VaultBalance), holder(&vault)),
        (of_vault(Table::VaultBalance, vec![1]), holder(&vault)),
        (
            with(Table::GlobalEntity, account.as_bytes(), vec![1]),
            holder(&account),
        ),
        (
            with(Table::EntityVault, &short, Vec::new()),
            SeedError::BadSubstateKey(short.clone()),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        store.seed(&rows).unwrap();
        let failed = seed_holders(&store).unwrap_err();
        assert!(
            matches!(&failed, SeedFailure::Rule(e) if *e == why),
            "{failed:?}"
        );
        assert_eq!(store.lookup(Table::Checkpoint, HOLDERS_KNOWN), Ok(None));
    }
}

#[test]
fn an_index_without_vaults_has_no_holders_and_knows_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    assert_eq!(seed_holders(&store).unwrap(), 0);
    let marked = store.lookup(Table::Checkpoint, HOLDERS_KNOWN);
    assert_eq!(marked, Ok(Some(Vec::new())));
}
