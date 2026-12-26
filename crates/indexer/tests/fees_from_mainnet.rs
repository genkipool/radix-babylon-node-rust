//! The fee and tip rows the indexer writes for real mainnet transactions equal the node's own fee
//! summary for the same versions (`/stream/transactions`), and a transaction that paid nothing
//! gets no row.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::collections::HashMap;

use radix_common::address::AddressBech32Decoder;
use radix_common::math::{CheckedAdd, Decimal};
use radix_common::network::NetworkDefinition;
use radix_common::types::{NodeId, PartitionNumber};
use radixd_index_store::{Applied, Rows, Store, Table};
use radixd_indexer::stretch_batch;
use radixd_ingest::{Ancestry, Parent};

fn decimal(v: &serde_json::Value) -> Decimal {
    Decimal::try_from(v.as_str().unwrap()).unwrap()
}

fn node_of(decoder: &AddressBech32Decoder, address: &str) -> NodeId {
    let (_, bytes) = decoder.validate_and_decode(address).unwrap();
    NodeId(bytes.try_into().unwrap())
}

/// The vaults and key-value stores made before the corpus pages (`RADIXD_VAULT_SEED`,
/// `RADIXD_KV_OWNERS`), each under its parent (and
/// the parent under its root), as the indexer would know them from earlier stretches.
fn seeded() -> Ancestry {
    let decoder = AddressBech32Decoder::new(&NetworkDefinition::mainnet());
    let path = radixd_testdata::var_or_mainnet("RADIXD_VAULT_SEED");
    let seed: HashMap<String, HashMap<String, Option<String>>> =
        serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
    let mut ancestry = Ancestry::default();
    let main = PartitionNumber(64);
    for (vault, info) in &seed {
        let get = |k: &str| node_of(&decoder, &info.get(k).cloned().flatten().unwrap());
        let (parent, root) = (get("parent"), get("root"));
        let owner = |node| Parent {
            node,
            partition: main,
        };
        ancestry.seed_vault(node_of(&decoder, vault), owner(parent), get("resource"));
        if parent != root {
            ancestry.seed_vault(parent, owner(root), root);
        }
    }
    let owners = radixd_testdata::var_or_mainnet("RADIXD_KV_OWNERS");
    let owners = radixd_testdata::read(owners).unwrap();
    let owners: HashMap<String, String> = serde_json::from_slice(&owners).unwrap();
    for (store, owner) in &owners {
        let parent = Parent {
            node: node_of(&decoder, owner),
            partition: main,
        };
        ancestry.restore_parent(node_of(&decoder, store), parent);
    }
    ancestry
}

/// Version → (fee, tip) as the node's official stream reports them.
fn official() -> HashMap<u64, (Decimal, Decimal)> {
    let mut out = HashMap::new();
    for path in radixd_testdata::var_or_mainnet("RADIXD_OFFICIAL_PAGES").split(',') {
        let page: serde_json::Value =
            serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
        for t in page["transactions"].as_array().unwrap() {
            let fs = &t["receipt"]["fee_summary"];
            let fee = [
                "xrd_total_execution_cost",
                "xrd_total_finalization_cost",
                "xrd_total_royalty_cost",
                "xrd_total_storage_cost",
                "xrd_total_tipping_cost",
            ]
            .iter()
            .map(|k| decimal(&fs[*k]))
            .fold(Decimal::ZERO, |a, b| a.checked_add(b).unwrap());
            let version = t["resultant_state_identifiers"]["state_version"]
                .as_u64()
                .unwrap();
            out.insert(version, (fee, decimal(&fs["xrd_total_tipping_cost"])));
        }
    }
    out
}

#[test]
fn fee_rows_equal_the_node_s_own_fee_summary() {
    let official = official();
    let mut rows = HashMap::new();
    let mut versions = Vec::new();
    let mut ancestry = seeded();
    // The pages are far apart on the ledger and an index refuses gaps: one index per page.
    for path in radixd_testdata::var_or_mainnet("RADIXD_N10A_PAGES").split(',') {
        let body = radixd_testdata::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        let stretch: Vec<_> = page
            .transactions
            .iter()
            .map(|t| {
                (
                    t.state_version,
                    radixd_ledger_types::decode_receipt(&t.receipt).unwrap(),
                )
            })
            .collect();
        versions.extend(stretch.iter().map(|(v, _)| *v));
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let batch = stretch_batch(&stretch, &mut ancestry, &store).unwrap();
        assert_eq!(store.commit(&batch).unwrap(), Applied::Written);
        for (k, v) in store.scan_prefix(Table::TxFee, b"").unwrap() {
            rows.insert(u64::from_be_bytes(k.as_slice().try_into().unwrap()), v);
        }
    }
    let (mut paying, mut tipping) = (0, 0);
    for v in &versions {
        let (fee, tip) = official[v];
        if fee.is_zero() {
            assert!(!rows.contains_key(v), "version {v} paid nothing");
            continue;
        }
        let want = [fee.attos().to_le_bytes(), tip.attos().to_le_bytes()].concat();
        assert_eq!(rows.get(v), Some(&want), "version {v}");
        paying += 1;
        tipping += usize::from(tip.is_positive());
    }
    assert_eq!(rows.len(), paying);
    // The corpus must hold paying transactions, or this test proves little. Tips are rare on
    // mainnet and the corpus holds none: its rows carry a zero tip, checked all the same.
    assert!(paying > 0, "{paying} paying");
    eprintln!(
        "{} transactions: {paying} fee rows ({tipping} with a tip) equal the node's",
        versions.len()
    );
}
