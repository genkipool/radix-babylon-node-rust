//! The `tx_marker` rows of the corpus' real mainnet transactions against what the mainnet
//! Gateway's `/stream/transactions` answers to each filter over the same versions: every version
//! it lists and no other. The questions name every kind of entity those transactions touch.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::collections::BTreeMap;

use radixd_index_store::{Marker, Rows, Store, Table, VaultEvent, decode_marker_version};
use radixd_index_store::{marker_key, marker_prefix};
use radixd_indexer::{all_markers, stretch_batch, transaction_markers};
use radixd_ledger_types::{LedgerTransactionReceipt, decode_receipt};
use radixd_manifest::ManifestClass;
use serde_json::Value;

#[path = "common/links.rs"]
mod links;
use links::{node_of, seeded};

/// The marker a recorded question asks for; `None` for one that takes more than a marker.
fn marker(filter: &Value) -> Option<Marker> {
    let first = |name: &str| Some(node_of(filter[name][0].as_str()?).0);
    let of = [
        (
            "affected_global_entities_filter",
            Marker::Affected as fn(_) -> _,
        ),
        ("event_global_emitters_filter", Marker::Emitter),
        (
            "manifest_accounts_deposited_into_filter",
            Marker::DepositedInto,
        ),
        (
            "manifest_accounts_withdrawn_from_filter",
            Marker::WithdrawnFrom,
        ),
        ("manifest_badges_presented_filter", Marker::Badge),
        ("manifest_resources_filter", Marker::Resource),
        (
            "accounts_with_manifest_owner_method_calls",
            Marker::OwnerCall,
        ),
        ("balance_change_resources_filter", Marker::BalanceChange),
    ];
    if let Some(found) = of.iter().find_map(|(name, of)| Some(of(first(name)?))) {
        return Some(found);
    }
    if let Some(asked) = filter["events_filter"].get(0) {
        let node = |name: &str| Some(node_of(asked[name].as_str()?).0);
        return Some(Marker::VaultEvent {
            event: match asked["event"].as_str()? {
                "Deposit" => VaultEvent::Deposit,
                _ => VaultEvent::Withdrawal,
            },
            emitter: node("emitter_address"),
            resource: node("resource_address"),
        });
    }
    if let Some(class) = filter["manifest_class_filter"]["class"].as_str() {
        let code = ManifestClass::named(class)?.code();
        return Some(
            if filter["manifest_class_filter"]["match_only_most_specific"] == true {
                Marker::MostSpecificClass(code)
            } else {
                Marker::Class(code)
            },
        );
    }
    if filter["transaction_status_filter"] == "Failure" {
        return Some(Marker::Failed);
    }
    if filter.as_object()?.len() > 1 {
        return None;
    }
    match filter["kind_filter"].as_str()? {
        "User" => Some(Marker::User),
        "EpochChange" => Some(Marker::EpochChange),
        _ => None,
    }
}

/// The rows a stretch of pages leaves, in an index of their own. A reader that takes each
/// transaction's markers at once finds the same ones.
fn index(paths: &str, dir: &std::path::Path) -> Store {
    let mut receipts: Vec<(u64, LedgerTransactionReceipt)> = Vec::new();
    let mut keys = Vec::new();
    let mut raws = Vec::new();
    for path in paths.split(',') {
        let body = radixd_testdata::read(path).unwrap();
        let page: Value = serde_json::from_slice(&body).unwrap();
        let first = page["transactions"][0]["state_version"].as_u64().unwrap();
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        for t in page.transactions {
            let receipt = decode_receipt(&t.receipt).unwrap();
            let markers = transaction_markers(&t.raw, &receipt.outcome);
            keys.extend(markers.into_iter().map(|m| marker_key(m, t.state_version)));
            receipts.push((t.state_version, receipt));
            raws.push(t.raw);
        }
    }
    let store = Store::open(dir, false).unwrap();
    let mut links = seeded();
    let mut batch = stretch_batch(&receipts, &mut links, &store).unwrap();
    for key in keys {
        batch.put(Table::TxMarker, key, Vec::new());
    }
    store.commit(&batch).unwrap();
    let mut at_once = std::collections::BTreeSet::new();
    for ((version, receipt), raw) in receipts.iter().zip(&raws) {
        let markers = all_markers(raw, receipt, &links).unwrap().into_iter();
        at_once.extend(markers.map(|marker| marker_key(marker, *version)));
    }
    let rows = store.scan_prefix(Table::TxMarker, b"").unwrap();
    assert!(rows.into_iter().map(|(key, _)| key).eq(at_once), "{paths}");
    store
}

#[test]
fn every_filter_lists_the_versions_the_gateway_lists() {
    let recorded = radixd_testdata::mainnet_dir().join("../gateway-mainnet/tx-markers.jsonl.zst");
    let recorded = radixd_testdata::read(recorded).unwrap();
    let mut stretches = vec![radixd_testdata::mainnet_series("epoch")];
    let runs = radixd_testdata::mainnet_series("n10a");
    stretches.extend(runs.split(',').map(str::to_owned));
    let dir = tempfile::tempdir().unwrap();
    let mut stores = BTreeMap::new();
    for (i, paths) in stretches.iter().enumerate() {
        let store = index(paths, &dir.path().join(i.to_string()));
        stores.insert(store.cursor().unwrap().unwrap(), store);
    }
    let (mut wrong, mut asked, mut found) = (Vec::new(), 0, 0);
    for line in String::from_utf8(recorded).unwrap().lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let Some(marker) = marker(&case["filter"]) else {
            continue;
        };
        let theirs: Vec<u64> = serde_json::from_value(case["versions"].clone()).unwrap();
        let prefix = marker_prefix(marker);
        let rows = stores[&case["to"].as_u64().unwrap()].scan_prefix(Table::TxMarker, &prefix);
        let ours = rows.unwrap().into_iter();
        let ours: Vec<u64> = ours
            .map(|(key, _)| decode_marker_version(&prefix, &key).unwrap())
            .collect();
        asked += 1;
        found += usize::from(!theirs.is_empty());
        if ours != theirs {
            wrong.push(format!(
                "{} ours {ours:?} theirs {theirs:?}",
                case["filter"]
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(asked > 250 && found > 100, "asked {asked}, found {found}");
}
