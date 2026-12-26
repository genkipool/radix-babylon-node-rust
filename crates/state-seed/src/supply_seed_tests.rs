#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::EntityType;
use radixd_index_store::{first_seen_order_key, u64_value, vault_balance_value};
use radixd_ledger_types::test_support::test_node;

use super::*;
use crate::rules::SeedRow;

const COIN: EntityType = EntityType::GlobalFungibleResourceManager;
const NFT: EntityType = EntityType::GlobalNonFungibleResourceManager;
const VAULT: EntityType = EntityType::InternalFungibleVault;

fn key(node: &NodeId) -> Vec<u8> {
    node.as_bytes().to_vec()
}

fn tokens(n: u64) -> U256 {
    U256::from(n) * ATTOS_PER_TOKEN
}

fn supply(minted: u64, burned: u64) -> Supply {
    Supply {
        minted: tokens(minted),
        burned: tokens(burned),
    }
}

/// A vault's resource, and its balance in tokens (none: the vault is gone).
fn vault(n: u8, resource: &NodeId, holds: Option<i64>) -> Vec<SeedRow> {
    let vault = key(&test_node(VAULT, n));
    let mut rows = vec![(Table::VaultResource, vault.clone(), key(resource))];
    rows.extend(holds.map(|tokens| {
        let attos = radix_common::math::Decimal::from(tokens).attos();
        let balance = vault_balance_value(attos.to_le_bytes(), 1);
        (Table::VaultBalance, vault, balance)
    }));
    rows
}

/// A non-fungible resource that has minted ids up to each of `counts`.
fn ids(resource: &NodeId, counts: &[u64]) -> Vec<SeedRow> {
    let entity = (Table::GlobalEntity, key(resource), u64_value(1));
    let minted = counts.iter().map(|n| {
        let order = first_seen_order_key(&resource.0, *n, 0, &n.to_be_bytes());
        (Table::NfMintOrder, order, u64_value(*n))
    });
    std::iter::once(entity).chain(minted).collect()
}

fn told(rows: &[SeedRow], burned: &Burned) -> Result<HashMap<NodeId, Supply>, String> {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.seed(rows).unwrap();
    supply_from_state(&store, burned).map_err(|e| format!("{e:?}"))
}

#[test]
fn a_supply_is_what_the_vaults_hold_and_the_burns_known_or_the_ids_tell() {
    let (coin, spent) = (test_node(COIN, 1), test_node(COIN, 2));
    let (idle, nft) = (test_node(COIN, 3), test_node(NFT, 4));
    let (burned_whole, unminted) = (test_node(NFT, 5), test_node(NFT, 6));
    let rows = [
        vault(10, &coin, Some(7)),
        vault(11, &coin, None),
        vault(12, &nft, Some(2)),
        vault(13, &idle, Some(0)),
        vault(14, &coin, Some(3)),
        vault(15, &spent, None),
        ids(&nft, &[1, 5]),
        ids(&burned_whole, &[3]),
        ids(&unminted, &[]),
    ]
    .concat();
    let burned = Burned::from([(coin, tokens(4)), (spent, tokens(6))]);
    assert_eq!(
        told(&rows, &burned).unwrap(),
        HashMap::from([
            (coin, supply(14, 4)),
            (spent, supply(6, 6)),
            (nft, supply(5, 3)),
            (burned_whole, supply(3, 3)),
        ])
    );
}

#[test]
fn rows_that_do_not_tell_a_supply_are_refused() {
    let (coin, nft) = (test_node(COIN, 1), test_node(NFT, 2));
    let of_vault = |n| format!("Rule(Holder({:?}))", test_node(VAULT, n));
    let none = Burned::new();
    let without_resource = |n| vault(n, &coin, Some(1)).split_off(1);
    // The last vault of all, and one before another.
    assert_eq!(told(&without_resource(10), &none), Err(of_vault(10)));
    let before = [without_resource(10), vault(11, &coin, Some(1))].concat();
    assert_eq!(told(&before, &none), Err(of_vault(10)));
    assert_eq!(told(&vault(10, &coin, Some(-1)), &none), Err(of_vault(10)));
    let mut cut = vault(10, &coin, Some(1));
    cut[1].2.pop();
    assert_eq!(told(&cut, &none), Err(of_vault(10)));

    let short = [(Table::VaultBalance, vec![1, 2], Vec::new())];
    assert_eq!(
        told(&short, &none),
        Err("Rule(BadSubstateKey([1, 2]))".into())
    );
    let mut count = ids(&nft, &[1]);
    count[1].2.pop();
    assert_eq!(told(&count, &none), Err(format!("Rule(Holder({nft:?}))")));
    // More ids held than were ever minted.
    let more = [vault(10, &nft, Some(2)), ids(&nft, &[1])].concat();
    assert_eq!(
        told(&more, &none),
        Err(format!("Rule(Supply(0, BurnedMoreThanMinted({nft:?})))"))
    );
    // Totals past 256 bits.
    let most = Burned::from([(coin, U256::MAX)]);
    assert_eq!(
        told(&vault(10, &coin, Some(1)), &most),
        Err("Rule(Supply(0, Overflow))".into())
    );
}
