//! A seed's end on real mainnet, then the pipeline: from a signed epoch proof (the checkpoint a
//! seed from the node's database leaves), the corpus' 6000 transactions across two more epoch
//! changes are verified and indexed. Each epoch change moves the checkpoint to the next proof,
//! each round update is kept, and a restart re-verifies from the last epoch start and ends with
//! the same tables. The vaults the pages touch but did not make are seeded as a seed would
//! leave them (`epoch-vault-seed`, recorded from the mainnet Gateway).
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::crypto::Hash;
use radix_common::network::NetworkDefinition;
use radix_common::types::NodeId;
use radixd_index_store::{Applied, Rows, Store, Table, split_versioned_key};
use radixd_indexer::{Pipeline, restore_ancestry, round_at, seed_end, stretch_batch};
use radixd_ledger_source::Transaction;
use radixd_ledger_types::{LedgerHashes, RoundInfo, round_update};

/// The partition a seeded vault is owned from, as in the other mainnet tests' seeds.
const MAIN: u8 = 64;

fn transactions() -> Vec<Transaction> {
    let mut out = Vec::new();
    for path in radixd_testdata::mainnet_series("epoch").split(',') {
        let body = radixd_testdata::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        out.extend(
            radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30)
                .unwrap()
                .transactions,
        );
    }
    out
}

/// The corpus' signed epoch proofs: version, roots and the round they close.
fn proofs() -> Vec<(u64, LedgerHashes, RoundInfo)> {
    let body = radixd_testdata::read(radixd_testdata::mainnet("epoch-proofs")).unwrap();
    let page = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    page["page"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let h = &p["ledger_header"];
            let hash = |k: &str| Hash::from_str(h["hashes"][k].as_str().unwrap()).unwrap();
            let roots = LedgerHashes {
                state_root: hash("state_tree_hash"),
                transaction_root: hash("transaction_tree_hash"),
                receipt_root: hash("receipt_tree_hash"),
            };
            let round = RoundInfo {
                epoch: h["epoch"].as_u64().unwrap(),
                round: h["round"].as_u64().unwrap(),
                proposer_timestamp_ms: h["proposer_timestamp_ms"].as_i64().unwrap(),
            };
            (h["state_version"].as_u64().unwrap(), roots, round)
        })
        .collect()
}

fn node_of(decoder: &AddressBech32Decoder, address: &str) -> NodeId {
    let (_, bytes) = decoder.validate_and_decode(address).unwrap();
    NodeId(bytes.try_into().unwrap())
}

/// A store as a seed at the first proof leaves it: the checkpoint and round at that proof, and
/// the vaults made before it under their owners.
fn seeded(dir: &std::path::Path) -> Arc<Store> {
    let (version, roots, round) = proofs()[0];
    let mut batch = seed_end(version, version, &roots, (version, &round)).unwrap();
    let decoder = AddressBech32Decoder::new(&NetworkDefinition::mainnet());
    let seed: HashMap<String, HashMap<String, String>> = serde_json::from_slice(
        &radixd_testdata::read(radixd_testdata::mainnet("epoch-vault-seed")).unwrap(),
    )
    .unwrap();
    let link = |batch: &mut radixd_index_store::Batch, child: NodeId, parent: NodeId| {
        let value = [parent.as_bytes(), &[MAIN]].concat();
        batch.put(Table::Parent, child.as_bytes().to_vec(), value);
    };
    for (vault, info) in &seed {
        let get = |k: &str| node_of(&decoder, &info[k]);
        let vault = node_of(&decoder, vault);
        link(&mut batch, vault, get("parent"));
        if get("parent") != get("root") {
            link(&mut batch, get("parent"), get("root"));
        }
        let resource = get("resource").as_bytes().to_vec();
        batch.put(Table::VaultResource, vault.as_bytes().to_vec(), resource);
    }
    let store = Arc::new(Store::open(dir, false).unwrap());
    assert_eq!(store.commit(&batch).unwrap(), Applied::Written);
    store
}

fn dump(store: &Store) -> Vec<Vec<radixd_index_store::Row>> {
    Table::ALL
        .iter()
        .map(|t| store.scan_prefix(*t, b"").unwrap())
        .collect()
}

/// Feeds pages of up to 1000 until the pipeline wants a version past `until`.
fn run(pipeline: &mut Pipeline, txs: &[Transaction], until: u64) -> usize {
    let mut written = 0;
    while pipeline.wanted_from() <= until {
        let from = pipeline.wanted_from();
        let start = txs.iter().position(|t| t.state_version == from).unwrap();
        let end = (start + 1000)
            .min(txs.len())
            .min(start + usize::try_from(until + 1 - from).unwrap());
        written += pipeline.take_page(&txs[start..end]).unwrap().written;
    }
    written
}

fn checkpoint(store: &Store) -> Vec<u8> {
    store
        .lookup(Table::Checkpoint, b"epoch_start")
        .unwrap()
        .unwrap()
}

fn encoded(version: u64, roots: &LedgerHashes) -> Vec<u8> {
    [
        &version.to_be_bytes()[..],
        &roots.state_root.0,
        &roots.transaction_root.0,
        &roots.receipt_root.0,
    ]
    .concat()
}

#[test]
fn from_a_seed_s_end_the_pipeline_crosses_real_epoch_changes_and_survives_a_restart() {
    let txs = transactions();
    let proofs = proofs();
    let top = txs.last().unwrap().state_version;
    assert_eq!(txs[0].state_version, proofs[0].0 + 1);

    let a = tempfile::tempdir().unwrap();
    let continuous = seeded(a.path());
    let mut pipeline = Pipeline::resume(continuous.clone(), 4096).unwrap();
    assert_eq!(pipeline.wanted_from(), proofs[0].0 + 1);
    // Up to the second proof, which is an epoch change: the checkpoint moves to it.
    assert_eq!(
        run(&mut pipeline, &txs, proofs[1].0),
        usize::try_from(proofs[1].0 - proofs[0].0).unwrap()
    );
    assert_eq!(checkpoint(&continuous), encoded(proofs[1].0, &proofs[1].1));
    assert_eq!(
        run(&mut pipeline, &txs, top),
        usize::try_from(top - proofs[1].0).unwrap()
    );
    assert_eq!(checkpoint(&continuous), encoded(proofs[2].0, &proofs[2].1));
    assert_eq!(continuous.cursor().unwrap(), Some(top));
    // Every round update is kept, and each version reads the round it was taken in.
    let mut rounds = 0;
    let mut last = Some(proofs[0].2);
    for t in &txs {
        if let Some(r) = round_update(&t.raw) {
            last = Some(r);
            rounds += 1;
        }
        assert_eq!(
            round_at(&*continuous, t.state_version)
                .unwrap()
                .map(|(_, round)| round),
            last,
            "{}",
            t.state_version
        );
    }
    assert!(rounds > 1000, "{rounds} round updates");

    // Stopped between the two epoch changes: a reopen re-verifies from the second proof,
    // rewrites nothing it holds and ends with the same tables.
    let b = tempfile::tempdir().unwrap();
    let store = seeded(b.path());
    let half = (proofs[1].0 + proofs[2].0) / 2;
    run(
        &mut Pipeline::resume(store.clone(), 4096).unwrap(),
        &txs,
        half,
    );
    drop(store);
    let store = Arc::new(Store::open(b.path(), false).unwrap());
    let mut reopened = Pipeline::resume(store.clone(), 4096).unwrap();
    assert_eq!(reopened.wanted_from(), proofs[1].0 + 1);
    assert_eq!(
        run(&mut reopened, &txs, top),
        usize::try_from(top - half).unwrap()
    );
    assert_eq!(dump(&continuous), dump(&store));
    eprintln!(
        "{} transactions from epoch proof {} verified and indexed, {rounds} round updates, \
         checkpoints at {} and {}; restart at {half} re-verified from {}, tables identical",
        txs.len(),
        proofs[0].0,
        proofs[1].0,
        proofs[2].0,
        proofs[1].0 + 1
    );
}

/// The receipts of the corpus, decoded.
fn receipts(txs: &[Transaction]) -> Vec<(u64, radixd_ledger_types::LedgerTransactionReceipt)> {
    txs.iter()
        .map(|t| {
            (
                t.state_version,
                radixd_ledger_types::decode_receipt(&t.receipt).unwrap(),
            )
        })
        .collect()
}

/// Indexes `receipts` in stretches of 1000, with the ancestry read back from the tables alone.
fn index_from_tables(
    store: &Store,
    receipts: &[(u64, radixd_ledger_types::LedgerTransactionReceipt)],
) {
    let mut ancestry = restore_ancestry(store).unwrap();
    for chunk in receipts.chunks(1000) {
        let batch = stretch_batch(chunk, &mut ancestry, store).unwrap();
        assert_eq!(store.commit(&batch).unwrap(), Applied::Written);
    }
}

#[test]
fn the_ancestry_restored_from_the_tables_carries_a_restart_across_real_epochs() {
    let receipts = receipts(&transactions());
    let half = receipts.len() / 2;
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // Without the seeded links the first vault the pages touch has no known owner.
    {
        let empty = tempfile::tempdir().unwrap();
        let store = Store::open(empty.path(), false).unwrap();
        let mut ancestry = restore_ancestry(&store).unwrap();
        assert!(stretch_batch(&receipts, &mut ancestry, &store).is_err());
    }
    let continuous = seeded(a.path());
    index_from_tables(&continuous, &receipts);
    let store = seeded(b.path());
    index_from_tables(&store, &receipts[..half]);
    drop(store);
    // A new process: the seed's links and those the first half wrote, nothing in memory.
    let store = Store::open(b.path(), false).unwrap();
    assert_eq!(store.cursor().unwrap(), Some(receipts[half - 1].0));
    index_from_tables(&store, &receipts[half..]);
    assert_eq!(dump(&continuous), dump(&store));
    for (table, rows) in
        [Table::Parent, Table::VaultResource].map(|t| (t, store.scan_prefix(t, b"").unwrap().len()))
    {
        assert!(rows > 219, "{table:?}: {rows} rows");
    }
}

#[test]
fn a_malformed_ancestry_row_is_refused_not_guessed() {
    let any = radix_common::constants::CONSENSUS_MANAGER.into_node_id();
    let good_parent = [any.as_bytes(), &[MAIN]].concat();
    let cases = [
        (
            Table::Parent,
            any.as_bytes()[..29].to_vec(),
            good_parent.clone(),
        ),
        (Table::Parent, any.as_bytes().to_vec(), vec![]),
        (
            Table::Parent,
            any.as_bytes().to_vec(),
            good_parent[1..].to_vec(),
        ),
        (
            Table::VaultResource,
            any.as_bytes()[..29].to_vec(),
            any.as_bytes().to_vec(),
        ),
        (
            Table::VaultResource,
            any.as_bytes().to_vec(),
            any.as_bytes()[1..].to_vec(),
        ),
    ];
    for (table, key, value) in cases {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let mut batch = radixd_index_store::Batch::new(1, 1);
        // A well-formed row of each kind first: only the bad one is refused.
        batch.put(
            Table::Parent,
            radix_common::constants::XRD
                .into_node_id()
                .as_bytes()
                .to_vec(),
            good_parent.clone(),
        );
        batch.put(
            Table::VaultResource,
            radix_common::constants::XRD
                .into_node_id()
                .as_bytes()
                .to_vec(),
            any.as_bytes().to_vec(),
        );
        batch.put(table, key.clone(), value.clone());
        store.commit(&batch).unwrap();
        let err = restore_ancestry(&store).unwrap_err();
        assert!(
            format!("{err:?}").contains("malformed ancestry row"),
            "{table:?} {key:?} {value:?}: {err:?}"
        );
    }
}

/// Lists the vaults the epoch pages touch without making them (`VAULT <address>` lines), for
/// `scripts/testdata/epoch-vault-seed.py` to record from a Gateway.
/// With a short window, `substate` keeps each entry's last row before it, and none before that.
#[test]
fn real_pages_leave_no_substate_row_the_window_does_not_need() {
    let txs = transactions();
    let dir = tempfile::tempdir().unwrap();
    let store = seeded(dir.path());
    let pipeline = Pipeline::resume(store.clone(), 4096).unwrap();
    let mut pipeline = pipeline.with_round_window(Some(500));
    for page in txs.chunks(20) {
        pipeline.take_page(page).unwrap();
    }
    let floor = txs.last().unwrap().state_version - 500;
    let keys = store.keys_from(Table::Substate, b"", usize::MAX).unwrap();
    let split = |k| split_versioned_key(k).unwrap();
    let rows: Vec<_> = keys.iter().map(|k| split(k)).collect();
    let stale = rows
        .windows(2)
        .filter(|w| w[0].0 == w[1].0 && w[1].1 <= floor);
    assert_eq!((rows.len(), stale.count()), (106, 0));
}

#[test]
#[ignore = "lists what to record; run by hand when the epoch pages change"]
#[allow(
    clippy::print_stdout,
    reason = "the list is the output, piped to the recording script"
)]
fn lists_the_vaults_to_record() {
    use radixd_ingest::{Ancestry, Parent};
    let receipts: Vec<_> = transactions()
        .iter()
        .map(|t| {
            (
                t.state_version,
                radixd_ledger_types::decode_receipt(&t.receipt).unwrap(),
            )
        })
        .collect();
    let any = radix_common::constants::CONSENSUS_MANAGER.into_node_id();
    let mut unknown: Vec<NodeId> = Vec::new();
    let empty_dir = tempfile::tempdir().expect("a temporary directory");
    let empty = Store::open(empty_dir.path(), false).expect("an empty index");
    loop {
        let mut ancestry = Ancestry::default();
        for v in &unknown {
            let owner = Parent {
                node: any,
                partition: radix_common::types::PartitionNumber(MAIN),
            };
            ancestry.seed_vault(*v, owner, radix_common::constants::XRD.into_node_id());
        }
        let Err(e) = radixd_indexer::stretch_batch(&receipts, &mut ancestry, &empty) else {
            break;
        };
        // UnknownOwner(NodeId("…")) or UnknownResource(NodeId("…")): the vault to record.
        let text = format!("{e:?}");
        let hex = text
            .split("Unknown")
            .nth(1)
            .and_then(|x| x.split("(NodeId(\"").nth(1))
            .and_then(|x| x.split('"').next())
            .unwrap_or_else(|| panic!("{text}"));
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        unknown.push(NodeId(bytes.try_into().unwrap()));
    }
    let encoder = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    for v in &unknown {
        println!("VAULT {}", encoder.encode(v.as_bytes()).unwrap());
    }
}
