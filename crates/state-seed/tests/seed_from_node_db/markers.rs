//! `tx_marker` rows from a node's receipts and raw transactions: over real mainnet pages, the
//! rows the follower writes from the same transactions (whose own match the mainnet Gateway's
//! filters), from the version the window or the node's pruning allows.
use super::*;
use radixd_index_store::{MARKERS_FROM, Marker, marker_key, parent_value, u64_value};
use radixd_indexer::{stretch_batch, transaction_markers};
use radixd_ingest::ChangeError;
use radixd_ledger_types::decode_receipt;
use radixd_state_seed::{MarkerSeed, seed_markers};

#[path = "../../../indexer/tests/common/links.rs"]
mod links;

pub(crate) type Transactions = Vec<radixd_ledger_source::Transaction>;
pub(crate) type TableRows = Vec<(Vec<u8>, Vec<u8>)>;

/// A run of consecutive mainnet pages.
pub(crate) fn pages(paths: &str) -> Transactions {
    let mut out = Vec::new();
    for path in paths.split(',') {
        let body = radixd_testdata::read(path).unwrap();
        let page: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let first = page["transactions"][0]["state_version"].as_u64().unwrap();
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        out.extend(page.transactions);
    }
    out
}

/// An index that followed `txs`: its marker, owner and resource rows.
fn followed(txs: &Transactions, dir: &Path) -> [TableRows; 3] {
    let store = Store::open(dir, false).unwrap();
    let receipts: Vec<_> = txs
        .iter()
        .map(|t| (t.state_version, decode_receipt(&t.receipt).unwrap()))
        .collect();
    let mut batch = stretch_batch(&receipts, &mut links::seeded(), &store).unwrap();
    for (t, (version, receipt)) in txs.iter().zip(&receipts) {
        for marker in transaction_markers(&t.raw, &receipt.outcome) {
            batch.put(Table::TxMarker, marker_key(marker, *version), Vec::new());
        }
    }
    store.commit(&batch).unwrap();
    [Table::TxMarker, Table::Parent, Table::VaultResource]
        .map(|t| store.scan_prefix(t, &[]).unwrap())
}

/// A node holding `txs`, but for the raw transactions of `without_raw`.
pub(crate) fn node_with(
    dir: &Path,
    txs: &[radixd_ledger_source::Transaction],
    without_raw: &[u64],
) -> NodeDb {
    let mut options = Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    let db = DB::open_cf(&options, dir.join("node"), FAMILIES).unwrap();
    for t in txs {
        let key = t.state_version.to_be_bytes();
        db.put_cf(db.cf_handle(RECEIPTS).unwrap(), key, &t.receipt)
            .unwrap();
        if !without_raw.contains(&t.state_version) {
            db.put_cf(db.cf_handle(RAW_TRANSACTIONS).unwrap(), key, &t.raw)
                .unwrap();
        }
    }
    drop(db);
    NodeDb::open_secondary(&dir.join("node"), &dir.join("sec")).unwrap()
}

/// A store with the owners and resources a seed has written before the markers.
fn store_with_links(dir: &Path, [_, parents, resources]: &[TableRows; 3]) -> Store {
    let store = Store::open(dir, false).unwrap();
    let (known, held) = links::links();
    let mut rows = Vec::new();
    for (node, parent) in known {
        let value = parent_value(parent.node.as_bytes(), parent.partition.0);
        rows.push((Table::Parent, node.as_bytes().to_vec(), value));
    }
    for (vault, resource) in held {
        let value = resource.as_bytes().to_vec();
        rows.push((Table::VaultResource, vault.as_bytes().to_vec(), value));
    }
    let of = |table, learned: &TableRows| {
        let learned = learned.clone().into_iter();
        learned.map(|(k, v)| (table, k, v)).collect::<Vec<_>>()
    };
    rows.extend(of(Table::Parent, parents));
    rows.extend(of(Table::VaultResource, resources));
    store.seed(&rows).unwrap();
    store
}

fn version_of(key: &[u8]) -> u64 {
    u64::from_be_bytes(*key.last_chunk::<8>().unwrap())
}

/// The follower's rows from `from` on, and what a seed that wrote them reports.
fn expected(all: &TableRows, from: u64) -> (TableRows, MarkerSeed) {
    let kept: TableRows = all
        .iter()
        .filter(|(key, _)| version_of(key) >= from)
        .cloned()
        .collect();
    let versions: std::collections::BTreeSet<u64> =
        kept.iter().map(|(key, _)| version_of(key)).collect();
    let report = MarkerSeed {
        from,
        transactions: versions.len() as u64,
        rows: kept.len() as u64,
    };
    (kept, report)
}

fn assert_marked(store: &Store, done: MarkerSeed, all: &TableRows, from: u64) {
    let (rows, report) = expected(all, from);
    assert_eq!(done, report);
    assert!(store.scan_prefix(Table::TxMarker, &[]).unwrap() == rows);
    assert_eq!(
        store.lookup(Table::Checkpoint, MARKERS_FROM),
        Ok(Some(u64_value(from)))
    );
}

#[test]
fn seeded_markers_are_what_the_follower_writes() {
    let mut runs = vec![radixd_testdata::mainnet_series("epoch")];
    let n10a = radixd_testdata::mainnet_series("n10a");
    runs.extend(n10a.split(',').map(str::to_owned));
    let mut rows = 0;
    for run in runs {
        let txs = pages(&run);
        let (first, tip) = (txs[0].state_version, txs.last().unwrap().state_version);
        let dir = tempfile::tempdir().unwrap();
        let follower = followed(&txs, &dir.path().join("followed"));
        rows += follower[0].len();
        let node = node_with(dir.path(), &txs, &[]);
        let store = store_with_links(&dir.path().join("index"), &follower);
        for threads in [1, 3] {
            // Everything the node keeps, asked for whole or by a window past it.
            for window in [
                None,
                Some(tip - first),
                Some(tip - first + 1),
                Some(u64::MAX),
            ] {
                let done = seed_markers(&node, &store, (tip, window), threads).unwrap();
                assert_marked(&store, done, &follower[0], first);
            }
            // A window inside it: a seed again, over the rows of the one before.
            let done = seed_markers(&node, &store, (tip, Some(10)), threads).unwrap();
            assert_marked(&store, done, &follower[0], tip - 10);
        }
    }
    assert!(rows > 1000, "{rows} rows in all");
}

#[test]
fn a_transaction_the_node_lacks_ends_the_markers_above_it() {
    let txs = pages(&radixd_testdata::mainnet_series("epoch"));
    let (first, tip) = (txs[0].state_version, txs.last().unwrap().state_version);
    let dir = tempfile::tempdir().unwrap();
    let follower = followed(&txs, &dir.path().join("followed"));
    let node = node_with(dir.path(), &txs, &[first + 20]);
    let store = store_with_links(&dir.path().join("index"), &follower);
    let done = seed_markers(&node, &store, (tip, None), 2).unwrap();
    assert_marked(&store, done, &follower[0], first + 21);
}

/// A window of more versions than one stretch, newest first, over several threads: the same
/// real transaction at every version.
#[test]
fn stretches_meet_without_gaps() {
    let txs = pages(&radixd_testdata::mainnet_series("epoch"));
    let dir = tempfile::tempdir().unwrap();
    let follower = followed(&txs, &dir.path().join("followed"));
    let user = Marker::User;
    let sent = follower[0]
        .iter()
        .find(|(key, _)| key == &marker_key(user, version_of(key)));
    let at = version_of(&sent.unwrap().0);
    let one = txs.iter().find(|t| t.state_version == at).unwrap();
    let tip = 40_000;
    let mut copies = Vec::new();
    for version in 1..=tip {
        let mut copy = one.clone();
        copy.state_version = version;
        copies.push(copy);
    }
    let node = node_with(dir.path(), &copies, &[]);
    let store = store_with_links(&dir.path().join("index"), &follower);
    for (window, from) in [(None, 1), (Some(2 * 16_384 - 1), tip - 2 * 16_384 + 1)] {
        let done = seed_markers(&node, &store, (tip, window), 3).unwrap();
        assert_eq!((done.from, done.transactions), (from, tip - from + 1));
        let prefix = radixd_index_store::marker_prefix(user);
        let rows = store.scan_prefix(Table::TxMarker, &prefix).unwrap();
        assert!(rows.iter().map(|(k, _)| version_of(k)).eq(from..=tip));
    }
}

#[test]
fn a_node_without_an_owner_stops_the_seed_unmarked() {
    let txs = pages(&radixd_testdata::mainnet_series("epoch"));
    let tip = txs.last().unwrap().state_version;
    let dir = tempfile::tempdir().unwrap();
    let node = node_with(dir.path(), &txs, &[]);
    let store = Store::open(&dir.path().join("index"), false).unwrap();
    store
        .seed(&[(Table::Checkpoint, MARKERS_FROM.to_vec(), u64_value(1))])
        .unwrap();
    let refused = seed_markers(&node, &store, (tip, None), 2).unwrap_err();
    assert!(
        matches!(
            refused,
            SeedFailure::Rule(SeedError::Markers(_, ChangeError::UnknownOwner(_)))
        ),
        "{refused:?}"
    );
    assert_eq!(store.lookup(Table::Checkpoint, MARKERS_FROM), Ok(None));
}
