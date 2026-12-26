//! `role_badge`, `role_badge_order` and `implicit_badge` rows from a node's receipts and raw
//! transactions: the ones the follower writes from the same mainnet transactions (whose own
//! match the mainnet Gateway's), and none of what the node does not keep whole.
use std::collections::BTreeMap;

use super::markers::{TableRows, Transactions, node_with, pages};
use super::*;
use radixd_index_store::{
    BADGES_FROM_GENESIS, IMPLICIT_FROM_GENESIS, first_seen_order_key, first_seen_value, u64_value,
};
use radixd_indexer::{implicit_rows, named_badges};
use radixd_ledger_types::{decode_receipt, transaction_hashes, transaction_kind};
use radixd_state_seed::{TotalsSeed, seed_totals};

const TABLES: [Table; 3] = [
    Table::RoleBadge,
    Table::RoleBadgeOrder,
    Table::ImplicitBadge,
];

fn rows(store: &Store) -> [TableRows; 3] {
    TABLES.map(|t| store.scan_prefix(t, &[]).unwrap())
}

/// Whether the badges rules ask for, and the implicit ones, are marked as whole.
fn marks(store: &Store) -> [bool; 2] {
    [BADGES_FROM_GENESIS, IMPLICIT_FROM_GENESIS]
        .map(|mark| store.lookup(Table::Checkpoint, mark).unwrap().is_some())
}

/// What a seed cut short may have left.
fn leftovers(store: &Store) {
    let mut left: Vec<_> = TABLES
        .into_iter()
        .map(|table| (table, vec![0xee; 80], vec![0; 12]))
        .collect();
    for mark in [BADGES_FROM_GENESIS, IMPLICIT_FROM_GENESIS] {
        left.push((Table::Checkpoint, mark.to_vec(), Vec::new()));
    }
    store.seed(&left).unwrap();
}

/// The seed of `node` over an index a seed cut short left rows in.
fn seeded(node: &NodeDb, dir: &Path, (tip, threads): (u64, usize)) -> (Store, TotalsSeed) {
    let store = Store::open(&dir.join(format!("index-{threads}")), false).unwrap();
    leftovers(&store);
    let done = seed_totals(node, &store, tip, threads).unwrap();
    (store, done)
}

#[test]
fn genesis_badges_are_those_the_follower_keeps() {
    let txs = pages(&radixd_testdata::mainnet("genesis-1"));
    let tip = txs.last().unwrap().state_version;
    let dir = tempfile::tempdir().unwrap();
    let followed = Arc::new(Store::open(&dir.path().join("followed"), false).unwrap());
    let mut pipeline = Pipeline::resume(followed.clone(), 16).unwrap();
    pipeline.take_page(&txs).unwrap();
    let expected = rows(&followed);
    assert!(expected[0].len() > 100, "{}", expected[0].len());
    assert_eq!(expected[2].len(), 27);
    let node = node_with(dir.path(), &txs, &[]);
    for threads in [1, 3] {
        let (store, done) = seeded(&node, dir.path(), (tip, threads));
        assert!(rows(&store) == expected, "{threads} threads");
        assert_eq!(marks(&store), [true, true]);
        let counts = (done.role_badges, done.implicit_badges);
        assert_eq!(counts, (expected[0].len() as u64, 27));
    }
}

/// A raw transaction that is not there counts also when its receipt adds nothing to any total.
#[test]
fn a_raw_transaction_lacking_from_an_idle_version_is_noticed() {
    let txs = twice();
    let tip = txs.len() as u64;
    let idle = txs.iter().rfind(|t| {
        let receipt = decode_receipt(&t.receipt).unwrap();
        let kind = transaction_kind(&t.raw);
        let hashes = transaction_hashes(&t.raw).unwrap();
        let told = implicit_rows(t.state_version, &receipt, kind.as_ref(), hashes.as_user());
        let told = told.unwrap();
        let supply = radixd_ingest::supply_changes(&receipt).unwrap();
        let emissions = radixd_ingest::validator_emissions(&receipt).unwrap();
        let named = named_badges(t.state_version, &receipt).unwrap();
        supply.is_empty() && emissions.is_empty() && named.is_empty() && told.is_empty()
    });
    let idle = idle.unwrap().state_version;
    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &txs, &[idle]);
    let (store, done) = seeded(&node, dir.path(), (tip, 2));
    assert_eq!(marks(&store), [true, false], "without version {idle}");
    assert_eq!(done.implicit_badges, 0);
}

/// Mainnet's genesis and then users' transactions, twice over, as one ledger: every badge of the
/// second round was seen before. Only those that burn nothing but the XRD of their fees, which
/// genesis minted: the ledger that minted the rest is not here.
fn twice() -> Transactions {
    let paths = radixd_testdata::mainnet_series("n10a");
    let mut once = pages(paths.split(',').next().unwrap());
    once.retain(|t| {
        let supply = radixd_ingest::supply_changes(&decode_receipt(&t.receipt).unwrap());
        supply
            .unwrap()
            .keys()
            .all(|resource| *resource == XRD.into_node_id())
    });
    assert!(once.len() > 10, "{}", once.len());
    let genesis = pages(&radixd_testdata::mainnet("genesis-1")).into_iter();
    let all = genesis.chain(once.clone()).chain(once);
    let numbered = (1..).zip(all).map(|(version, mut transaction)| {
        transaction.state_version = version;
        transaction
    });
    numbered.collect()
}

/// The rows of `txs` read first to last, each badge's first sighting kept (the follower itself
/// refuses a ledger whose vaults it did not see filled).
fn first_to_last(txs: &Transactions) -> [TableRows; 3] {
    let mut rows = [(); 3].map(|()| BTreeMap::new());
    let mut asked: BTreeMap<Vec<u8>, u64> = BTreeMap::new();
    for t in txs {
        let version = t.state_version;
        let receipt = decode_receipt(&t.receipt).unwrap();
        let [roles, order, implicit] = &mut rows;
        for (place, (badge, entity)) in (0..).zip(named_badges(version, &receipt).unwrap()) {
            let pair = [&badge[..], entity.as_bytes()].concat();
            if roles.contains_key(&pair) {
                continue;
            }
            roles.insert(pair, first_seen_value(version, place));
            let key = first_seen_order_key(&badge, version, place, entity.as_bytes());
            let count = asked.entry(badge).or_default();
            *count += 1;
            order.insert(key, u64_value(*count));
        }
        let hashes = transaction_hashes(&t.raw).unwrap();
        let kind = transaction_kind(&t.raw);
        let told = implicit_rows(version, &receipt, kind.as_ref(), hashes.as_user());
        for (key, value) in told.unwrap() {
            implicit.entry(key).or_insert(value);
        }
    }
    rows.map(|table| table.into_iter().collect())
}

#[test]
fn the_oldest_sighting_stays_and_what_is_not_whole_is_left_out() {
    let txs = twice();
    let tip = txs.len() as u64;
    let dir = tempfile::tempdir().unwrap();
    let expected = first_to_last(&txs);
    assert!(
        expected[2].len() > 27,
        "signers, and not only genesis's blueprints"
    );
    let node = node_with(dir.path(), &txs, &[]);
    for threads in [1, 3] {
        let (store, done) = seeded(&node, dir.path(), (tip, threads));
        assert!(rows(&store) == expected, "{threads} threads");
        assert_eq!(marks(&store), [true, true]);
        assert_eq!(done.implicit_badges, expected[2].len() as u64);
    }
    // Without a raw transaction, first or not, no telling who signed; the rules are whole.
    for lacking in [1, 7] {
        let dir = tempfile::tempdir().unwrap();
        let node = node_with(dir.path(), &txs, &[lacking]);
        let (store, done) = seeded(&node, dir.path(), (tip, 2));
        let [roles, order, implicit] = rows(&store);
        assert!([&roles, &order] == [&expected[0], &expected[1]] && implicit.is_empty());
        assert_eq!(marks(&store), [true, false]);
        assert_eq!(done.implicit_badges, 0);
    }
    // Without a receipt, neither.
    for lacking in [1, 7] {
        let mut kept = txs.clone();
        kept.remove(lacking - 1);
        let dir = tempfile::tempdir().unwrap();
        let node = node_with(dir.path(), &kept, &[]);
        let (store, done) = seeded(&node, dir.path(), (tip, 2));
        assert!(rows(&store).iter().all(Vec::is_empty));
        assert_eq!(marks(&store), [false, false]);
        assert_eq!((done.role_badges, done.implicit_badges), (0, 0));
    }
}

#[test]
fn a_raw_transaction_that_is_not_one_stops_the_seed() {
    let mut txs = twice();
    txs[2].raw = vec![0x4d, 1, 2];
    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &txs, &[]);
    let store = Store::open(&dir.path().join("index"), false).unwrap();
    let refused = seed_totals(&node, &store, txs.len() as u64, 1).unwrap_err();
    let told = matches!(
        refused,
        SeedFailure::Rule(SeedError::Transaction(3, ref what)) if what == "its kind"
    );
    assert!(told, "{refused:?}");
    assert_eq!(marks(&store), [false, false]);
}
