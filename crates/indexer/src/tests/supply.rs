//! `resource_supply` rows: a resource's running totals, carried across stretches through the
//! index. Simulated events; mainnet's genesis is checked against its Gateway in
//! `genesis_entity_details_answer_as_the_mainnet_gateway` (api-compat).
use radix_common::math::U256;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::{Emitter, EventTypeIdentifier};
use radixd_ledger_types::ApplicationEvent;

use super::*;

fn event(resource: NodeId, name: &str, data: Vec<u8>) -> ApplicationEvent {
    ApplicationEvent {
        type_id: EventTypeIdentifier(Emitter::Method(resource, ModuleId::Main), name.into()),
        data,
    }
}

fn fungible(resource: NodeId, mint: bool, amount: &str) -> ApplicationEvent {
    let name = if mint {
        "MintFungibleResourceEvent"
    } else {
        "BurnFungibleResourceEvent"
    };
    let amount = Decimal::try_from(amount).unwrap_or_default();
    event(
        resource,
        name,
        scrypto_encode(&(amount,)).unwrap_or_default(),
    )
}

fn ids(resource: NodeId, mint: bool, ns: &[u64]) -> ApplicationEvent {
    let name = if mint {
        "MintNonFungibleResourceEvent"
    } else {
        "BurnNonFungibleResourceEvent"
    };
    let ids: IndexSet<NonFungibleLocalId> =
        ns.iter().map(|n| NonFungibleLocalId::integer(*n)).collect();
    event(resource, name, scrypto_encode(&(ids,)).unwrap_or_default())
}

fn with_events(events: Vec<ApplicationEvent>) -> LedgerTransactionReceipt {
    let mut r = empty_receipt();
    r.application_events = events;
    r
}

fn tokens(n: &str) -> U256 {
    U256::try_from(Decimal::try_from(n).unwrap_or_default().attos()).unwrap_or_default()
}

/// Every row of `resource`: (version, minted, burned).
fn rows(store: &Store, resource: &NodeId) -> Vec<(u64, U256, U256)> {
    #![allow(clippy::unwrap_used, reason = "test")]
    store
        .scan_prefix(Table::ResourceSupply, resource.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(key, value)| {
            let version = u64::from_be_bytes(key[NodeId::LENGTH..].try_into().unwrap());
            let s = Supply::from_bytes(&value).unwrap();
            (version, s.minted, s.burned)
        })
        .collect()
}

#[test]
fn a_resources_totals_run_across_transactions_and_stretches() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let coin = node(EntityType::GlobalFungibleResourceManager, 1);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 2);
    let stretch = |receipts: &[(u64, LedgerTransactionReceipt)]| {
        store
            .commit(&stretch_batch(receipts, &mut Ancestry::default(), &store).unwrap())
            .unwrap();
    };
    stretch(&[
        (1, with_events(vec![fungible(coin, true, "100")])),
        (2, empty_receipt()),
        (
            3,
            with_events(vec![
                fungible(coin, false, "0.5"),
                ids(nft, true, &[1, 2, 3]),
            ]),
        ),
    ]);
    // The next stretch reads the totals back from the index.
    stretch(&[
        (
            4,
            with_events(vec![ids(nft, false, &[2]), fungible(coin, true, "1")]),
        ),
        (5, with_events(vec![fungible(coin, false, "0.25")])),
    ]);
    assert_eq!(
        rows(&store, &coin),
        vec![
            (1, tokens("100"), U256::ZERO),
            (3, tokens("100"), tokens("0.5")),
            (4, tokens("101"), tokens("0.5")),
            (5, tokens("101"), tokens("0.75")),
        ]
    );
    assert_eq!(
        rows(&store, &nft),
        vec![(3, tokens("3"), U256::ZERO), (4, tokens("3"), tokens("1"))]
    );
    assert!(
        store
            .lookup(Table::Checkpoint, SUPPLY_FROM_GENESIS)
            .unwrap()
            .is_some()
    );
}

#[test]
fn an_index_not_filled_from_genesis_writes_no_supply_rows() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let coin = node(EntityType::GlobalFungibleResourceManager, 1);
    let burn = || with_events(vec![fungible(coin, false, "5")]);
    // An empty index from a later version (a seed's end), and one past genesis without the mark
    // (made before supply rows existed): a burn of what was minted before is not an error.
    for cursor in [None, Some(1)] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        if let Some(cursor) = cursor {
            store.commit(&Batch::new(cursor, cursor)).unwrap();
        }
        let batch = stretch_batch(&[(2, burn())], &mut Ancestry::default(), &store).unwrap();
        store.commit(&batch).unwrap();
        assert!(rows(&store, &coin).is_empty());
        assert_eq!(
            store.lookup(Table::Checkpoint, SUPPLY_FROM_GENESIS),
            Ok(None)
        );
    }
    // With the mark, the same burn needs its mints.
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut mark = Batch::new(1, 1);
    mark.put(Table::Checkpoint, SUPPLY_FROM_GENESIS.to_vec(), Vec::new());
    store.commit(&mark).unwrap();
    assert_eq!(
        stretch_batch(&[(2, burn())], &mut Ancestry::default(), &store),
        Err(IndexError::Supply(
            2,
            SupplyError::BurnedMoreThanMinted(coin)
        ))
    );
}

#[test]
fn burning_more_than_was_minted_or_a_malformed_row_stops_the_stretch() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let coin = node(EntityType::GlobalFungibleResourceManager, 1);
    let other = node(EntityType::GlobalFungibleResourceManager, 5);
    let over = [
        (1, with_events(vec![fungible(coin, true, "1")])),
        (
            2,
            with_events(vec![fungible(coin, false, "1.000000000000000001")]),
        ),
    ];
    assert_eq!(
        stretch_batch(&over, &mut Ancestry::default(), &store),
        Err(IndexError::Supply(
            2,
            SupplyError::BurnedMoreThanMinted(coin)
        ))
    );
    let bad = [(1, with_events(vec![fungible(coin, true, "-1")]))];
    assert_eq!(
        stretch_batch(&bad, &mut Ancestry::default(), &store),
        Err(IndexError::Supply(1, SupplyError::Negative(coin)))
    );
    // A row of another resource just below is not this one's.
    let mut seed = Batch::new(1, 1);
    seed.put(Table::Checkpoint, SUPPLY_FROM_GENESIS.to_vec(), Vec::new());
    seed.put(
        Table::ResourceSupply,
        [other.as_bytes(), &5u64.to_be_bytes()[..]].concat(),
        Supply::default().to_bytes().to_vec(),
    );
    seed.put(
        Table::ResourceSupply,
        [coin.as_bytes(), &5u64.to_be_bytes()[..]].concat(),
        vec![1, 2, 3],
    );
    store.commit(&seed).unwrap();
    let fresh = node(EntityType::GlobalFungibleResourceManager, 3);
    let ok = [(20, with_events(vec![fungible(fresh, false, "0")]))];
    assert!(stretch_batch(&ok, &mut Ancestry::default(), &store).is_ok());
    let next = [(20, with_events(vec![fungible(coin, true, "1")]))];
    assert_eq!(
        stretch_batch(&next, &mut Ancestry::default(), &store),
        Err(IndexError::Store(20, "malformed ResourceSupply row".into()))
    );
}
