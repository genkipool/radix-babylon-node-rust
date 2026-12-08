#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use std::sync::Arc;

use radix_common::crypto::Hash;
use radix_common::network::NetworkDefinition;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{Batch, Store, Table, entity_vault_value, vault_balance_value};
use radixd_indexer::seed_end;
use radixd_ledger_types::{LedgerHashes, RoundInfo};
use serde_json::{Value, json};

use super::{ApiState, router};

fn node(kind: EntityType, n: u32) -> NodeId {
    let mut bytes = [0u8; NodeId::LENGTH];
    bytes[0] = kind as u8;
    bytes[1..5].copy_from_slice(&n.to_be_bytes());
    NodeId(bytes)
}

/// An index at version 50 in epoch 9, round 4, with one account holding 1.5 of one resource.
fn index(dir: &std::path::Path) -> (Store, String) {
    let store = Store::open(dir, false).unwrap();
    let account = node(EntityType::GlobalAccount, 1);
    let resource = node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let mut rows = Batch::new(1, 49);
    rows.put(
        Table::EntityVault,
        [account.as_bytes(), resource.as_bytes(), vault.as_bytes()].concat(),
        entity_vault_value(12, 0),
    );
    let attos = radix_common::math::Decimal::try_from("1.5")
        .unwrap()
        .attos()
        .to_le_bytes();
    rows.put(
        Table::VaultBalance,
        vault.as_bytes().to_vec(),
        vault_balance_value(attos, 40),
    );
    store.commit(&rows).unwrap();
    let roots = LedgerHashes {
        state_root: Hash([1; 32]),
        transaction_root: Hash([2; 32]),
        receipt_root: Hash([3; 32]),
    };
    let round = RoundInfo {
        epoch: 9,
        round: 4,
        proposer_timestamp_ms: 1_765_234_567_890,
    };
    store
        .commit(&seed_end(50, 48, &roots, &round).unwrap())
        .unwrap();
    let address = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::stokenet())
        .encode(account.as_bytes())
        .unwrap();
    (store, address)
}

/// Starts the router on a free port and runs `client` against its base URL.
fn with_server(store: Store, client: impl FnOnce(&str) + Send + 'static) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = router(Arc::new(ApiState {
            store: Arc::new(store),
            network: NetworkDefinition::stokenet(),
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        tokio::task::spawn_blocking(move || client(&base))
            .await
            .unwrap();
        server.abort();
    });
}

fn post(base: &str, body: &Value) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .post(&format!("{base}/state/entity/page/fungibles"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .unwrap();
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap();
    (status, serde_json::from_str(&text).unwrap())
}

#[test]
fn an_account_page_is_served_with_the_ledger_state_of_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let (status, body) = post(base, &json!({"address": address}));
        assert_eq!(status, 200);
        assert_eq!(
            body["ledger_state"],
            json!({
                "network": "stokenet",
                "state_version": 50,
                "proposer_round_timestamp": "2025-12-08T22:56:07.890Z",
                "epoch": 9,
                "round": 4
            })
        );
        assert_eq!(body["total_count"], 1);
        assert_eq!(body["items"][0]["aggregation_level"], "Global");
        assert_eq!(body["items"][0]["amount"], "1.5");
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 40);
        assert_eq!(body["address"], address.as_str());

        let (status, body) = post(
            base,
            &json!({"address": address, "aggregation_level": "Vault", "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200);
        assert_eq!(body["items"][0]["vaults"]["total_count"], 1);
    });
}

#[test]
fn bad_requests_are_refused_in_the_gateway_s_error_shape() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        for (body, path) in [
            (json!({}), "address"),
            (json!({"address": "account_tdx_2_bad"}), "Address"),
            (
                json!({"address": address, "aggregation_level": "Other"}),
                "aggregation_level",
            ),
            (json!({"address": address, "cursor": "00"}), "AtLedgerState"),
            (
                json!({"address": address, "at_ledger_state": {"state_version": 49}}),
                "AtLedgerState",
            ),
            (
                json!({"address": address, "cursor": "zz", "at_ledger_state": {"state_version": 50}}),
                "Cursor",
            ),
        ] {
            let (status, answer) = post(base, &body);
            assert_eq!(status, 400, "{body}");
            assert_eq!(answer["code"], 400);
            assert_eq!(answer["details"]["type"], "InvalidRequestError");
            assert_eq!(
                answer["details"]["validation_errors"][0]["path"], path,
                "{body}"
            );
            assert!(answer["trace_id"].as_str().unwrap().starts_with("00-"));
        }
    });
}

#[test]
fn an_index_without_a_ledger_state_says_it_is_not_synced() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    with_server(store, |base| {
        let (status, body) = post(
            base,
            &json!({"address": "account_tdx_2_12yqqvfw7jnsgqat6jxzkezljclhdutrlgf9x8rq2a4sh8x3v7sxcnm"}),
        );
        assert_eq!(status, 503);
        assert_eq!(body["details"]["type"], "NotSyncedUpError");
    });
}
