//! Reads at an earlier version the index holds no ledger state for, when an asked entity did
//! not exist yet: "Entity not found" for it, as the mainnet Gateway answers (lab check
//! `api_compare_created.py`), on every route that takes `at_ledger_state` and names entities.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

use radix_common::address::AddressBech32Encoder;
use radix_common::crypto::Hash;
use radix_common::network::NetworkDefinition;
use radixd_index_store::{Rows, Store, Table};
use radixd_ledger_types::{LedgerHashes, RoundInfo};
use serde_json::{Value, json};

use super::{genesis_index, post_to, with_mainnet_server};

/// The genesis index as a seeded one: ledger states known only from version 10 on.
fn seeded(dir: &std::path::Path) -> Store {
    let store = genesis_index(dir);
    let round = RoundInfo {
        epoch: 32_717,
        round: 0,
        proposer_timestamp_ms: 0,
    };
    let roots = LedgerHashes {
        state_root: Hash([0; 32]),
        transaction_root: Hash([0; 32]),
        receipt_root: Hash([0; 32]),
    };
    let mut batch = radixd_indexer::seed_end(10, 0, &roots, (10, &round)).unwrap();
    batch.delete(Table::Round, 0u64.to_be_bytes().to_vec());
    store.commit(&batch).unwrap();
    store
}

/// The global entities whose address starts with `kind`, with their creation versions,
/// earliest first.
fn created(store: &Store, kind: u8) -> Vec<(u64, String)> {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let mut out: Vec<(u64, String)> = store
        .scan_prefix(Table::GlobalEntity, &[kind])
        .unwrap()
        .into_iter()
        .map(|(key, value)| {
            let at = u64::from_be_bytes(value.as_slice().try_into().unwrap());
            (at, enc.encode(&key).unwrap())
        })
        .collect();
    out.sort();
    out
}

fn at(body: Value, version: u64) -> Value {
    let mut body = body;
    body["at_ledger_state"] = json!({ "state_version": version });
    body
}

fn assert_not_found(answer: &(u16, Value), address: &str) {
    let (status, body) = answer;
    assert_eq!(*status, 404, "{body}");
    assert_eq!(body["details"]["type"], "EntityNotFoundError", "{body}");
    assert_eq!(body["details"]["address"], address, "{body}");
}

fn assert_refused(answer: &(u16, Value)) {
    let (status, body) = answer;
    assert_eq!(*status, 400, "{body}");
    assert_eq!(
        body["details"]["validation_errors"][0]["path"], "AtLedgerState",
        "{body}"
    );
}

#[test]
fn every_route_answers_entity_not_found_before_its_entities_exist() {
    let dir = tempfile::tempdir().unwrap();
    let store = seeded(dir.path());
    let fungibles = created(&store, 0x5d);
    let non_fungibles = created(&store, 0x9a);
    let packages = created(&store, 0x0d);
    let (fungible_at, fungible) = fungibles.last().cloned().unwrap();
    let (nf_at, nf) = non_fungibles.last().cloned().unwrap();
    // An entity that existed before both, and one created after the first package.
    let (old_at, old) = packages.first().cloned().unwrap();
    assert!(old_at < fungible_at && old_at < nf_at, "{packages:?}");
    assert!(fungible_at > 1 && nf_at > 1);
    let (late_at, late) = fungibles
        .iter()
        .chain(&non_fungibles)
        .max()
        .cloned()
        .unwrap();
    with_mainnet_server(store, move |base| {
        let ask = |route: &str, body: Value, version: u64| post_to(base, route, &at(body, version));
        // The entity asked about.
        for route in [
            "/state/entity/page/metadata",
            "/state/entity/page/fungibles",
            "/state/entity/page/non-fungibles",
        ] {
            let answer = ask(route, json!({ "address": late }), late_at - 1);
            assert_not_found(&answer, &late);
            // Existed then: the version still cannot be read here.
            assert_refused(&ask(route, json!({ "address": old }), late_at - 1));
        }
        // A resource asked about, the owner existing then.
        let answer = ask(
            "/state/entity/page/fungible-vaults",
            json!({ "address": old, "resource_address": fungible }),
            fungible_at - 1,
        );
        assert_not_found(&answer, &fungible);
        let answer = ask(
            "/state/entity/page/non-fungible-vaults",
            json!({ "address": old, "resource_address": nf }),
            nf_at - 1,
        );
        assert_not_found(&answer, &nf);
        // Neither existed: the owner, which the Gateway looks up first.
        let answer = ask(
            "/state/entity/page/fungible-vaults",
            json!({ "address": nf, "resource_address": fungible }),
            fungible_at.min(nf_at) - 1,
        );
        assert_not_found(&answer, &nf);
        // The non-fungible resource's own routes.
        for (route, body) in [
            ("/state/non-fungible/ids", json!({ "resource_address": nf })),
            (
                "/state/non-fungible/data",
                json!({ "resource_address": nf, "non_fungible_ids": ["#1#"] }),
            ),
            (
                "/state/non-fungible/location",
                json!({ "resource_address": nf, "non_fungible_ids": ["#1#"] }),
            ),
        ] {
            assert_not_found(&ask(route, body.clone(), nf_at - 1), &nf);
            // Not reached yet: refused, the resource exists or not.
            let (status, refusal) = ask(route, body, 1_000);
            assert_eq!(status, 400, "{refusal}");
        }
    });
}
