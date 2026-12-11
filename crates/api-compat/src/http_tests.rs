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
use radixd_index_store::{
    Batch, Store, Table, entity_vault_value, nf_order_key, nf_order_value, vault_balance_value,
    vault_history_key,
};
use radixd_indexer::seed_end;
use radixd_ledger_types::{LedgerHashes, RoundInfo};
use serde_json::{Value, json};

use super::{ApiState, router};

pub(super) fn node(kind: EntityType, n: u32) -> NodeId {
    let mut bytes = [0u8; NodeId::LENGTH];
    bytes[0] = kind as u8;
    bytes[1..5].copy_from_slice(&n.to_be_bytes());
    NodeId(bytes)
}

/// An index at version 50 in epoch 9, round 4 (its round update at 47, the first it has), with
/// one account holding 1.5 of one resource (vault created at 12, written at 40) and a
/// transaction at 45 that changed the balances of a second account.
/// The global entities' `global_entity` rows: created at `at`.
fn created_at(rows: &mut Batch, entities: &[NodeId], at: u64) {
    for entity in entities {
        rows.put(
            Table::GlobalEntity,
            entity.as_bytes().to_vec(),
            at.to_be_bytes().to_vec(),
        );
    }
}

pub(super) fn index(dir: &std::path::Path) -> (Store, String) {
    let store = Store::open(dir, false).unwrap();
    let account = node(EntityType::GlobalAccount, 1);
    let resource = node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let mut rows = Batch::new(1, 49);
    // As in a real index, the global entities have their creation (before the first round).
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    created_at(&mut rows, &[account, resource, nft], 1);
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
    // A non-fungible vault holding #1 (seen at 20) and #6 (seen at 30).
    let nf_vault = node(EntityType::InternalNonFungibleVault, 6);
    rows.put(
        Table::EntityVault,
        [account.as_bytes(), nft.as_bytes(), nf_vault.as_bytes()].concat(),
        entity_vault_value(20, 0),
    );
    rows.put(
        Table::VaultBalance,
        nf_vault.as_bytes().to_vec(),
        vault_balance_value(
            radix_common::math::Decimal::from(2).attos().to_le_bytes(),
            30,
        ),
    );
    for (first, n) in [(20u64, 1u64), (30, 6)] {
        rows.put(
            Table::NfOrder,
            nf_order_key(nf_vault.as_bytes(), first, 0),
            nf_order_value(
                true,
                &radix_common::data::scrypto::scrypto_encode(
                    &radix_common::prelude::NonFungibleLocalId::integer(n),
                )
                .unwrap(),
            ),
        );
    }
    let other = node(EntityType::GlobalAccount, 9);
    rows.put(
        Table::EntityTx,
        [other.as_bytes(), &45u64.to_be_bytes()[..]].concat(),
        Vec::new(),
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
        .commit(&seed_end(50, 48, &roots, (47, &round)).unwrap())
        .unwrap();
    let address = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::stokenet())
        .encode(account.as_bytes())
        .unwrap();
    (store, address)
}

/// Starts the router on a free port and runs `client` against its base URL.
pub(super) fn with_server(store: Store, client: impl FnOnce(&str) + Send + 'static) {
    with_server_at(store, None, || 0, None, client);
}

/// The fixture's round: proposer timestamp 1 765 234 567 890 ms.
const ROUND_MS: i64 = 1_765_234_567_890;

fn with_server_at(
    store: Store,
    max_lag: Option<std::time::Duration>,
    now_ms: fn() -> i64,
    node_tip: Option<Arc<super::NodeTip>>,
    client: impl FnOnce(&str) + Send + 'static,
) {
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
            max_lag,
            now_ms,
            node_tip,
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
                "proposer_round_timestamp": "2025-12-08T22:56:07.89Z",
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
            // Not base64, and without a version: both refused, the cursor listed first.
            (json!({"address": address, "cursor": "00"}), "Cursor"),
            // Before the first round the index knows, and not reached yet.
            (
                json!({"address": address, "at_ledger_state": {"state_version": 46}}),
                "AtLedgerState",
            ),
            // Past the tip (50): the Gateway's "other error", path "?".
            (
                json!({"address": address, "at_ledger_state": {"state_version": 51}}),
                "?",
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

#[test]
fn an_earlier_version_is_served_while_the_entity_is_as_it_was_then() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let (status, body) = post(
            base,
            &json!({"address": address, "at_ledger_state": {"state_version": 48}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 48);
        assert_eq!(body["ledger_state"]["round"], 4);
        assert_eq!(body["items"][0]["amount"], "1.5");
    });
}

#[test]
fn an_earlier_version_of_a_changed_entity_reads_from_history_or_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    // The second account (balances changed at 45) asked about 47 is fine; the first one,
    // written at 40, is not readable at 39 — but 39 is before the index's rounds anyway, so
    // move the history back to tell the two reasons apart.
    let mut rows = Batch::new(51, 51);
    let early = RoundInfo {
        epoch: 9,
        round: 1,
        proposer_timestamp_ms: 1,
    };
    rows.put(
        Table::Round,
        30u64.to_be_bytes().to_vec(),
        early.to_bytes().to_vec(),
    );
    // The second account's vault: created at 35 holding 3, deleted at 51 (its row stays, its
    // balance goes, its history ends with nothing).
    let other = node(EntityType::GlobalAccount, 9);
    let resource = node(EntityType::GlobalFungibleResourceManager, 2);
    let gone = node(EntityType::InternalFungibleVault, 10);
    rows.put(
        Table::EntityTx,
        [other.as_bytes(), &51u64.to_be_bytes()[..]].concat(),
        Vec::new(),
    );
    rows.put(
        Table::EntityVault,
        [other.as_bytes(), resource.as_bytes(), gone.as_bytes()].concat(),
        entity_vault_value(35, 0),
    );
    let three = radix_common::math::Decimal::from(3).attos().to_le_bytes();
    rows.put(
        Table::VaultHistory,
        vault_history_key(gone.as_bytes(), 35),
        three.to_vec(),
    );
    rows.put(
        Table::VaultHistory,
        vault_history_key(gone.as_bytes(), 51),
        Vec::new(),
    );
    store.commit(&rows).unwrap();
    let other_address =
        radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::stokenet())
            .encode(other.as_bytes())
            .unwrap();
    with_server(store, move |base| {
        // Written at 40 with no history before: readable at 40, not at 39.
        let (status, _) = post(
            base,
            &json!({"address": address, "at_ledger_state": {"state_version": 40}}),
        );
        assert_eq!(status, 200);
        let (status, body) = post(
            base,
            &json!({"address": address, "at_ledger_state": {"state_version": 39}}),
        );
        assert_eq!(status, 400);
        assert_eq!(
            body["details"]["validation_errors"][0]["path"],
            "AtLedgerState"
        );
        // Changed at 51, when its vault went: at 50 the history still holds it.
        let (status, body) = post(
            base,
            &json!({"address": other_address, "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 1);
        assert_eq!(body["items"][0]["amount"], "3");
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 35);
        assert_eq!(body["ledger_state"]["state_version"], 50);
        // Before the vault was created, the account held nothing.
        let (status, body) = post(
            base,
            &json!({"address": other_address, "at_ledger_state": {"state_version": 31}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 0);
        let (status, body) = post(
            base,
            &json!({"address": other_address, "at_ledger_state": {"state_version": 51}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 0);
    });
}

pub(super) fn post_to(base: &str, route: &str, body: &Value) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .post(&format!("{base}{route}"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .unwrap();
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap();
    (status, serde_json::from_str(&text).unwrap())
}

#[test]
fn the_vaults_route_answers_and_refuses_as_the_gateway_does() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    let enc = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let resource = enc
        .encode(node(EntityType::GlobalFungibleResourceManager, 2).as_bytes())
        .unwrap();
    let non_fungible = enc
        .encode(node(EntityType::GlobalNonFungibleResourceManager, 5).as_bytes())
        .unwrap();
    with_server(store, move |base| {
        let route = "/state/entity/page/fungible-vaults";
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": address, "resource_address": resource}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 1);
        assert_eq!(body["items"][0]["amount"], "1.5");
        assert_eq!(body["resource_address"], resource.as_str());

        let (status, body) = post_to(base, route, &json!({"address": address}));
        assert_eq!(status, 400);
        assert_eq!(
            body["details"]["validation_errors"][0]["path"],
            "resource_address"
        );

        let (status, body) = post_to(
            base,
            route,
            &json!({"address": address, "resource_address": "resource_tdx_2_bad"}),
        );
        assert_eq!(status, 400);
        assert_eq!(
            body["details"]["validation_errors"][0]["path"],
            "ResourceAddress"
        );

        let (status, body) = post_to(
            base,
            route,
            &json!({"address": address, "resource_address": non_fungible}),
        );
        assert_eq!(status, 400);
        assert_eq!(body["message"], "Invalid entity");
        assert_eq!(body["details"]["type"], "InvalidEntityError");
        assert_eq!(body["details"]["address"], non_fungible.as_str());
    });
}

#[test]
fn the_status_routes_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = index(dir.path());
    with_server(store, move |base| {
        let (status, body) = post_to(base, "/status/gateway-status", &json!({}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 50);
        assert_eq!(body["release_info"]["open_api_schema_version"], "v1.10.6");
        let (status, body) = post_to(base, "/status/network-configuration", &json!({}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["network_name"], "stokenet");
        assert_eq!(
            body["well_known_addresses"]["xrd"],
            "resource_tdx_2_1tknxxxxxxxxxradxrdxxxxxxxxx009923554798xxxxxxxxxtfd2jc"
        );
    });
}

#[test]
fn the_non_fungibles_route_answers_both_levels_and_refuses_metadata_it_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/page/non-fungibles";
        let (status, body) = post_to(base, route, &json!({"address": address}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 1);
        assert_eq!(body["items"][0]["aggregation_level"], "Global");
        assert_eq!(body["items"][0]["amount"], 2);
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 30);
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": address, "aggregation_level": "Vault",
                    "opt_ins": {"non_fungible_include_nfids": true}}),
        );
        assert_eq!(status, 200, "{body}");
        let vault = &body["items"][0]["vaults"]["items"][0];
        assert_eq!(vault["total_count"], 2);
        assert_eq!(vault["items"], json!(["#6#", "#1#"]));
        // The fungibles page does not list the non-fungible vault.
        let (_, fungibles) = post(base, &json!({"address": address}));
        assert_eq!(fungibles["total_count"], 1);
    });
}

#[test]
fn an_earlier_version_reads_non_fungible_counts_from_history_but_not_ids() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    // The account's non-fungible vault went from 2 ids (since 30) to 5 at 51.
    let account = node(EntityType::GlobalAccount, 1);
    let nf_vault = node(EntityType::InternalNonFungibleVault, 6);
    let count = |n: u64| radix_common::math::Decimal::from(n).attos().to_le_bytes();
    let mut rows = Batch::new(51, 51);
    rows.put(
        Table::EntityTx,
        [account.as_bytes(), &51u64.to_be_bytes()[..]].concat(),
        Vec::new(),
    );
    rows.put(
        Table::VaultBalance,
        nf_vault.as_bytes().to_vec(),
        vault_balance_value(count(5), 51),
    );
    for (version, n) in [(30u64, 2u64), (51, 5)] {
        rows.put(
            Table::VaultHistory,
            vault_history_key(nf_vault.as_bytes(), version),
            count(n).to_vec(),
        );
    }
    store.commit(&rows).unwrap();
    let at = move |version: u64, extra: Value| {
        let mut body = json!({"address": address, "at_ledger_state": {"state_version": version}});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        body
    };
    with_server(store, move |base| {
        let route = "/state/entity/page/non-fungibles";
        let (status, body) = post_to(base, route, &at(50, json!({})));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 50);
        assert_eq!(body["items"][0]["amount"], 2);
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 30);
        let (status, body) = post_to(base, route, &at(51, json!({})));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["amount"], 5);
        // Per vault, the count without the ids; with them, refused.
        let (status, body) = post_to(base, route, &at(50, json!({"aggregation_level": "Vault"})));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["vaults"]["items"][0]["total_count"], 2);
        let ids = json!({"aggregation_level": "Vault",
                         "opt_ins": {"non_fungible_include_nfids": true}});
        let (status, body) = post_to(base, route, &at(50, ids.clone()));
        assert_eq!(status, 400, "{body}");
        assert_eq!(
            body["details"]["validation_errors"][0]["path"],
            "AtLedgerState"
        );
        // At Global the ids are not read, so the opt-in does not matter.
        let global_ids = json!({"opt_ins": {"non_fungible_include_nfids": true}});
        let (status, _) = post_to(base, route, &at(50, global_ids));
        assert_eq!(status, 200);
        let (status, _) = post_to(base, route, &at(51, ids));
        assert_eq!(status, 200);
    });
}

/// [`index`] with a `name` on its fungible resource (written at 21) and on its non-fungible
/// one (at 51).
fn named_resources_index(dir: &std::path::Path) -> (Store, String) {
    use radix_common::data::scrypto::scrypto_encode;
    use radix_engine_interface::object_modules::metadata::MetadataValue;
    use radixd_index_store::kv_entry_value;
    let (store, address) = index(dir);
    let name = scrypto_encode(&"name".to_string()).unwrap();
    let mut rows = Batch::new(51, 51);
    for (resource, text, version) in [
        (
            node(EntityType::GlobalFungibleResourceManager, 2),
            "Coin",
            21u64,
        ),
        (
            node(EntityType::GlobalNonFungibleResourceManager, 5),
            "Cards",
            51,
        ),
    ] {
        let value = scrypto_encode(&MetadataValue::String(text.into())).unwrap();
        rows.put(
            Table::MetadataEntry,
            [resource.as_bytes(), &name[..], &version.to_be_bytes()[..]].concat(),
            kv_entry_value(Some(&value), version == 51),
        );
    }
    store.commit(&rows).unwrap();
    (store, address)
}

#[test]
fn the_resource_pages_add_each_resource_s_explicit_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = named_resources_index(dir.path());
    with_server(store, move |base| {
        for (route, name, locked) in [
            ("/state/entity/page/fungibles", "Coin", false),
            ("/state/entity/page/non-fungibles", "Cards", true),
        ] {
            let (status, body) = post_to(
                base,
                route,
                &json!({"address": address,
                        "opt_ins": {"explicit_metadata": ["symbol", "name", "name"]}}),
            );
            assert_eq!(status, 200, "{route}: {body}");
            let found = &body["items"][0]["explicit_metadata"];
            assert_eq!(found["total_count"], 1, "{route}: {body}");
            assert_eq!(found["items"][0]["key"], "name");
            assert_eq!(found["items"][0]["value"]["typed"]["value"], name);
            assert_eq!(found["items"][0]["is_locked"], locked);
            // Kept with the per-vault level, next to the vaults.
            let (status, body) = post_to(
                base,
                route,
                &json!({"address": address, "aggregation_level": "Vault",
                        "opt_ins": {"explicit_metadata": ["symbol"]}}),
            );
            assert_eq!(status, 200, "{route}: {body}");
            let item = &body["items"][0];
            assert_eq!(
                item["explicit_metadata"],
                json!({"total_count": 0, "items": []})
            );
            assert_eq!(item["vaults"]["total_count"], 1);
            // None asked, or an empty list: left out, as the Gateway does.
            for opt_ins in [json!({}), json!({"explicit_metadata": []})] {
                let (status, body) = post_to(
                    base,
                    route,
                    &json!({"address": address, "opt_ins": opt_ins}),
                );
                assert_eq!(status, 200, "{route}: {body}");
                assert!(
                    body["items"][0].get("explicit_metadata").is_none(),
                    "{body}"
                );
            }
        }
    });
}

#[test]
fn the_resource_pages_refuse_explicit_metadata_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let too_many: Vec<String> = (0..21).map(|i| format!("k{i}")).collect();
        for route in [
            "/state/entity/page/fungibles",
            "/state/entity/page/non-fungibles",
        ] {
            let (status, body) = post_to(
                base,
                route,
                &json!({"address": address, "opt_ins": {"explicit_metadata": too_many}}),
            );
            assert_eq!(status, 400, "{route}");
            assert_eq!(
                body["details"]["validation_errors"][0],
                json!({"path": "OptIns.ExplicitMetadata",
                       "errors": ["Maximum 20 explicit metadata properties are allowed."]})
            );
            let (status, body) = post_to(
                base,
                route,
                &json!({"address": address,
                        "opt_ins": {"explicit_metadata": ["name", " ", "x".repeat(101)]}}),
            );
            assert_eq!(status, 400, "{route}");
            let paths: Vec<_> = body["details"]["validation_errors"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["path"].clone())
                .collect();
            assert_eq!(
                paths,
                [
                    json!("OptIns.ExplicitMetadata[1]"),
                    json!("OptIns.ExplicitMetadata[2]")
                ]
            );
        }
    });
}

#[test]
fn behind_the_clock_reads_at_the_top_and_construction_are_refused_as_not_synced() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    // 1 minute and 31.5 seconds behind.
    with_server_at(
        store,
        Some(super::MAX_LAG),
        || ROUND_MS + 91_500,
        None,
        move |base| {
            let (status, body) = post(base, &json!({"address": address}));
            assert_eq!(status, 500, "{body}");
            assert_eq!(
                body["details"],
                json!({"type": "NotSyncedUpError", "request_type": "Read",
                       "current_sync_delay_seconds": 91, "max_allowed_sync_delay_seconds": 30})
            );
            assert_eq!(
                body["message"],
                "The Gateway API cannot return current results as its database is not \
                 sufficiently up to date with the Network's Ledger (it is currently 1 minute, \
                 31 seconds behind)"
            );
            let (status, body) = post_to(base, "/transaction/construction", &json!({}));
            assert_eq!(status, 500);
            assert_eq!(body["details"]["request_type"], "Construction");
            // A read at a version is not a read at the top: no lag check.
            let (status, _) = post(
                base,
                &json!({"address": address, "at_ledger_state": {"state_version": 50}}),
            );
            assert_eq!(status, 200);
        },
    );
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    // Exactly 30 s behind still answers.
    with_server_at(
        store,
        Some(super::MAX_LAG),
        || ROUND_MS + 30_000,
        None,
        move |base| {
            let (status, _) = post(base, &json!({"address": address}));
            assert_eq!(status, 200);
            let (status, body) = post_to(base, "/transaction/construction", &json!({}));
            assert_eq!(status, 200);
            assert_eq!(
                body,
                json!({"ledger_state": {"network": "stokenet", "state_version": 50,
                    "proposer_round_timestamp": "2025-12-08T22:56:07.89Z", "epoch": 9, "round": 4}})
            );
        },
    );
}

#[test]
fn a_quiet_network_is_not_an_index_behind() {
    // 91.5 s since the index's round, but the node had nothing newer, was level with the
    // network and was seen 2 s ago: answered. Anything else falls back to the clock.
    let now = ROUND_MS + 91_500;
    let cases: [(u64, Option<u64>, i64, u16); 6] = [
        (50, Some(50), now - 2_000, 200),
        (50, Some(50 + super::NODE_TARGET_SLACK), now - 2_000, 200),
        (51, Some(51), now - 2_000, 500),
        (50, Some(51 + super::NODE_TARGET_SLACK), now - 2_000, 500),
        (50, None, now - 2_000, 500),
        (50, Some(50), now - super::NODE_TIP_MAX_AGE_MS - 1, 500),
    ];
    for (top, target, seen, want) in cases {
        let dir = tempfile::tempdir().unwrap();
        let (store, address) = index(dir.path());
        let tip = Arc::new(super::NodeTip::new());
        tip.record(top, target, seen);
        with_server_at(
            store,
            Some(super::MAX_LAG),
            || ROUND_MS + 91_500,
            Some(tip),
            move |base| {
                let (status, body) = post(base, &json!({"address": address}));
                assert_eq!(status, want, "{top} {target:?} {seen}: {body}");
                let (status, _) = post_to(base, "/transaction/construction", &json!({}));
                assert_eq!(status, want);
            },
        );
    }
    // Never seen: the clock decides.
    assert!(!super::NodeTip::new().level_with(50, now));
}

/// The base index plus, at 51: the non-fungible vault owned by an internal component of the
/// account; #1 in it since 20, #3 since 48; #6 burned at 51; bytes id [0a] burned at 30.
fn locations_index(dir: &std::path::Path) -> Store {
    use radix_common::data::scrypto::model::NonFungibleLocalId;
    use radix_common::data::scrypto::scrypto_encode;
    use radixd_index_store::nf_location_value;
    let (store, _) = index(dir);
    let account = node(EntityType::GlobalAccount, 1);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let nf_vault = node(EntityType::InternalNonFungibleVault, 6);
    let component = node(EntityType::InternalGenericComponent, 7);
    let mut rows = Batch::new(51, 51);
    // The vault belongs to an internal component, which belongs to the account.
    rows.put(
        Table::Parent,
        nf_vault.as_bytes().to_vec(),
        [component.as_bytes(), &[64][..]].concat(),
    );
    rows.put(
        Table::Parent,
        component.as_bytes().to_vec(),
        [account.as_bytes(), &[64][..]].concat(),
    );
    let key = |n: u64| {
        [
            nft.as_bytes(),
            &scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()[..],
        ]
        .concat()
    };
    rows.put(
        Table::NfLocation,
        key(1),
        nf_location_value(20, Some(nf_vault.as_bytes())),
    );
    rows.put(
        Table::NfLocation,
        key(3),
        nf_location_value(48, Some(nf_vault.as_bytes())),
    );
    rows.put(Table::NfLocation, key(6), nf_location_value(51, None));
    // A bytes id, whose canonical text is lowercase hex.
    rows.put(
        Table::NfLocation,
        [
            nft.as_bytes(),
            &scrypto_encode(&NonFungibleLocalId::bytes(vec![0x0a]).unwrap()).unwrap()[..],
        ]
        .concat(),
        nf_location_value(30, None),
    );
    store.commit(&rows).unwrap();
    store
}

#[test]
fn locations_answer_in_the_order_asked_with_ancestors_or_the_burn() {
    use radix_common::address::AddressBech32Encoder;
    let dir = tempfile::tempdir().unwrap();
    let store = locations_index(dir.path());
    let account = node(EntityType::GlobalAccount, 1);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let nf_vault = node(EntityType::InternalNonFungibleVault, 6);
    let component = node(EntityType::InternalGenericComponent, 7);
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let resource = address(&nft);
    let route = "/state/non-fungible/location";
    let (vault, parent, global) = (address(&nf_vault), address(&component), address(&account));
    let fungible = address(&node(EntityType::GlobalFungibleResourceManager, 2));
    with_server(store, move |base| {
        // Unknown (#99#), unparsable (#01#) and non-canonical ([0A]) ids are left out, as the
        // Gateway's text match leaves them out.
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": resource,
                    "non_fungible_ids": ["#6#", "#99#", "#01#", "[0A]", "#1#", "#3#", "[0a]"]}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 51);
        assert_eq!(body["resource_address"], resource.as_str());
        let held = |id: &str, at: u64| {
            json!({"non_fungible_id": id, "owning_vault_address": vault,
                   "owning_vault_parent_ancestor_address": parent,
                   "owning_vault_global_ancestor_address": global,
                   "is_burned": false, "last_updated_at_state_version": at})
        };
        assert_eq!(
            body["non_fungible_ids"],
            json!([
                {"non_fungible_id": "#6#", "is_burned": true, "last_updated_at_state_version": 51},
                held("#1#", 20),
                held("#3#", 48),
                {"non_fungible_id": "[0a]", "is_burned": true, "last_updated_at_state_version": 30}
            ])
        );
        // At 50 the ids not moved since are answered; #6 (burned at 51) is not.
        let at = |v: u64, ids: Value| {
            json!({"resource_address": resource, "non_fungible_ids": ids,
                   "at_ledger_state": {"state_version": v}})
        };
        let (status, body) = post_to(base, route, &at(50, json!(["#1#", "#3#"])));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 50);
        assert_eq!(body["non_fungible_ids"][1], held("#3#", 48));
        let (status, _) = post_to(base, route, &at(50, json!(["#1#", "#6#"])));
        assert_eq!(status, 400);
        let (status, _) = post_to(base, route, &at(47, json!(["#3#"])));
        assert_eq!(status, 400);
        // The Gateway's checks.
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": []}),
        );
        assert_eq!(status, 400);
        assert_eq!(
            body["details"]["validation_errors"][0]["path"],
            "NonFungibleIds"
        );
        let many: Vec<String> = (0..101).map(|n| format!("#{n}#")).collect();
        let (status, _) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": many}),
        );
        assert_eq!(status, 400);
        let hundred: Vec<String> = (0..100).map(|n| format!("#{n}#")).collect();
        let (status, _) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": hundred}),
        );
        assert_eq!(status, 200);
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": fungible, "non_fungible_ids": ["#1#"]}),
        );
        assert_eq!(status, 400);
        assert_eq!(body["details"]["type"], "InvalidEntityError");
    });
}

#[test]
fn a_bad_at_ledger_state_is_refused_never_read_as_the_top() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let at = |selector: Value| json!({"address": address, "at_ledger_state": selector});
        for (selector, path) in [
            (json!({"state_version": 0}), "AtLedgerState.StateVersion"),
            (json!({"state_version": -5}), "AtLedgerState.StateVersion"),
            // Read as 2 (rounded half to even), a version the index has no state for.
            (json!({"state_version": 1.5}), "AtLedgerState"),
            // Newtonsoft's error, keyed with the member after its path.
            (
                json!({"state_version": 18_446_744_073_709_551_615u64}),
                "at_ledger_state.state_version.at_ledger_state",
            ),
            (
                json!({"state_version": 50, "epoch": 9}),
                "AtLedgerState.Epoch",
            ),
            (json!({}), "AtLedgerState"),
            (json!(50), "at_ledger_state"),
        ] {
            let (status, body) = post(base, &at(selector.clone()));
            assert_eq!(status, 400, "{selector}: {body}");
            assert_eq!(
                body["details"]["validation_errors"][0]["path"], path,
                "{selector}"
            );
        }
        // Null, and a version that is right (also as text, as Newtonsoft reads it), still
        // answer.
        let (status, _) = post(base, &at(Value::Null));
        assert_eq!(status, 200);
        let (status, body) = post(base, &at(json!({"state_version": "50"})));
        assert_eq!(
            (status, &body["ledger_state"]["state_version"]),
            (200, &json!(50))
        );
        let (status, body) = post(base, &at(json!({"state_version": 50})));
        assert_eq!(status, 200);
        assert_eq!(body["ledger_state"]["state_version"], 50);
    });
}

#[test]
fn a_timestamp_an_epoch_or_a_round_names_a_version_from_the_index_s_rounds() {
    let dir = tempfile::tempdir().unwrap();
    // One round row: epoch 9 round 4 from version 47, at 2025-12-08T22:56:07.890Z; tip 50.
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let at = |selector: Value| json!({"address": address, "at_ledger_state": selector});
        for (selector, version) in [
            (json!({"timestamp": "2025-12-08T22:56:08Z"}), 50),
            (json!({"timestamp": "2025-12-08T22:56:07.890Z"}), 50),
            (json!({"epoch": 9, "round": 4}), 47),
        ] {
            let (status, body) = post(base, &at(selector.clone()));
            assert_eq!(status, 200, "{selector}: {body}");
            assert_eq!(body["ledger_state"]["state_version"], version, "{selector}");
        }
        for (selector, path, message) in [
            // Before the first round the index keeps: refused as any version before it.
            (
                json!({"timestamp": "2025-12-08T22:56:07Z"}),
                "AtLedgerState",
                "",
            ),
            (json!({"epoch": 9}), "AtLedgerState", ""),
            (json!({"epoch": 9, "round": 3}), "AtLedgerState", ""),
            // No such round or epoch yet: the Gateway's words.
            (
                json!({"epoch": 9, "round": 5}),
                "?",
                "Epoch 9 round 5 is beyond the end of the known ledger or invalid",
            ),
            (
                json!({"epoch": 10}),
                "?",
                "Epoch 10 is beyond the end of the known ledger or invalid",
            ),
        ] {
            let (status, body) = post(base, &at(selector.clone()));
            assert_eq!(status, 400, "{selector}: {body}");
            let error = &body["details"]["validation_errors"][0];
            assert_eq!(error["path"], path, "{selector}: {body}");
            if !message.is_empty() {
                assert_eq!(error["errors"][0], message, "{selector}");
                assert_eq!(body["message"], "One or more errors occurred");
            }
        }
    });
}

fn post_raw(base: &str, route: &str, body: &str) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .post(&format!("{base}{route}"))
        .header("Content-Type", "application/json")
        .send(body)
        .unwrap();
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap();
    (status, serde_json::from_str(&text).unwrap())
}

/// The first refusal's path and its messages.
fn refusal(body: &Value) -> (String, Vec<String>) {
    let first = &body["details"]["validation_errors"][0];
    (
        first["path"].as_str().unwrap_or_default().to_owned(),
        first["errors"]
            .as_array()
            .map(|e| {
                e.iter()
                    .filter_map(|m| m.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// Runs `client` against a server over the [`index`] fixture, with its account's address and
/// a request maker for the fungibles page.
fn with_account(client: impl FnOnce(&str, &str) + Send + 'static) {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| client(base, &address));
}

const FUNGIBLES: &str = "/state/entity/page/fungibles";

fn with_field(address: &str, field: &str, v: Value) -> Value {
    let mut body = json!({ "address": address });
    body[field] = v;
    body
}

#[test]
fn odd_limits_and_levels_are_read_or_refused_as_the_gateway_reads_them() {
    with_account(move |base, address| {
        let with = |field: &str, v: Value| with_field(address, field, v);
        let ask = |body: &Value| post_to(base, FUNGIBLES, body);
        // limit_per_page: checked though not read on this page.
        for (v, path) in [
            (json!(0), "LimitPerPage"),
            (json!(-1), "LimitPerPage"),
            (json!(1.5), "limit_per_page"),
            (json!(1.0), "limit_per_page"),
            (json!(true), "limit_per_page"),
            (json!(2_147_483_648u64), "limit_per_page"),
        ] {
            let (status, body) = ask(&with("limit_per_page", v.clone()));
            assert_eq!((status, refusal(&body).0.as_str()), (400, path), "{v}");
        }
        // Newtonsoft reads a number in text as the number.
        for v in [
            json!(1),
            json!(1000),
            json!(2_147_483_647),
            json!("10"),
            Value::Null,
        ] {
            let (status, body) = ask(&with("limit_per_page", v.clone()));
            assert_eq!(status, 200, "{v}: {body}");
            assert_eq!(body["total_count"], 1);
        }
        // aggregation_level: names in any case and spacing, or the numbers 1 and 2; an empty
        // text is none.
        for (v, level) in [
            (json!(""), "Global"),
            (json!(" vault "), "Vault"),
            (json!("VAULT"), "Vault"),
            (json!(2), "Vault"),
            (json!("2"), "Vault"),
            (json!("gLoBaL"), "Global"),
            (json!(1), "Global"),
            (json!("1"), "Global"),
        ] {
            let (status, body) = ask(&with("aggregation_level", v.clone()));
            assert_eq!(status, 200, "{v}: {body}");
            assert_eq!(body["items"][0]["aggregation_level"], level, "{v}");
        }
        for (v, path, message) in [
            (
                json!(0),
                "AggregationLevel",
                "'Aggregation Level' has a range of values which does not include '0'.",
            ),
            (
                json!("3"),
                "AggregationLevel",
                "'Aggregation Level' has a range of values which does not include '3'.",
            ),
            (
                json!(true),
                "aggregation_level",
                "Unexpected token Boolean when parsing enum.",
            ),
            (
                json!(1.5),
                "aggregation_level",
                "Unexpected token Float when parsing enum.",
            ),
        ] {
            let (status, body) = ask(&with("aggregation_level", v.clone()));
            let (got_path, got) = refusal(&body);
            assert_eq!((status, got_path.as_str()), (400, path), "{v}");
            assert!(got[0].starts_with(message), "{v}: {got:?}");
        }
    });
}

#[test]
fn odd_cursors_and_addresses_are_read_or_refused_as_the_gateway_reads_them() {
    let mainnet = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::mainnet())
        .encode(node(EntityType::GlobalAccount, 1).as_bytes())
        .unwrap();
    with_account(move |base, address| {
        let with = |field: &str, v: Value| with_field(address, field, v);
        let ask = |body: &Value| post_to(base, FUNGIBLES, body);
        // A cursor is checked as given: an empty one wants a version too, a number is read as
        // its text (not base64).
        let (status, body) = ask(&with("cursor", json!("")));
        assert_eq!(
            (status, refusal(&body).0.as_str()),
            (400, "AtLedgerState"),
            "{body}"
        );
        let (status, body) = ask(&with("cursor", json!(5)));
        assert_eq!(status, 400);
        assert_eq!(refusal(&body).0, "Cursor");
        // Addresses: null or blank is empty, another network's says so, not text is refused.
        let refused = |v: Value| {
            let (status, body) = ask(&json!({ "address": v }));
            assert_eq!(status, 400);
            refusal(&body)
        };
        assert_eq!(
            refused(Value::Null),
            (
                "Address".into(),
                vec!["'Address' must not be empty.".into()]
            )
        );
        assert_eq!(
            refused(json!("  ")),
            (
                "Address".into(),
                vec![
                    "'Address' must not be empty.".into(),
                    "'Address' must be a valid Bech32M-encoded RadixAddress.".into()
                ]
            )
        );
        assert_eq!(
            refused(json!(mainnet)),
            (
                "Address".into(),
                vec![
                    "'Address' doesn't belong to this network. Expected network Hrp suffix: \
                     tdx_2_"
                        .into()
                ]
            )
        );
        assert_eq!(
            refused(json!("account_tdx_2_1xyz")),
            (
                "Address".into(),
                vec!["'Address' must be a valid Bech32M-encoded RadixAddress.".into()]
            )
        );
        // Newtonsoft reads a number as its text.
        assert_eq!(
            refused(json!(7)),
            (
                "Address".into(),
                vec!["'Address' must be a valid Bech32M-encoded RadixAddress.".into()]
            )
        );
        // non_fungible_include_nfids is a boolean (null is no boolean: the member is added to
        // the key, as the Gateway's input formatter adds it).
        for (v, path) in [
            (json!("yes"), "opt_ins.non_fungible_include_nfids"),
            (Value::Null, "opt_ins.non_fungible_include_nfids.opt_ins"),
        ] {
            let (status, body) = post_to(
                base,
                "/state/entity/page/non-fungibles",
                &json!({"address": address, "opt_ins": {"non_fungible_include_nfids": v}}),
            );
            assert_eq!(status, 400, "{v}");
            assert_eq!(refusal(&body).0, path);
        }
    });
}

#[test]
fn odd_bodies_are_refused_as_the_gateway_refuses_them() {
    with_account(move |base, address| {
        // Bodies: empty, not an object, a field given twice, required fields missing (each,
        // with where the body ends).
        let raw = |body: &str| {
            let (status, answer) = post_raw(base, FUNGIBLES, body);
            assert_eq!(status, 400, "{body}");
            refusal(&answer)
        };
        assert_eq!(
            raw(" "),
            (
                String::new(),
                vec!["A non-empty request body is required.".into()]
            )
        );
        assert_eq!(
            raw("null"),
            (
                String::new(),
                vec!["A non-empty request body is required.".into()]
            )
        );
        assert_eq!(
            raw("{"),
            (
                String::new(),
                vec!["Unexpected end when reading JSON. Path '', line 1, position 1.".into()]
            )
        );
        // A field given twice: the last one read.
        let twice = format!(r#"{{"address": "{address}", "address": "x"}}"#);
        assert_eq!(raw(&twice).0, "Address");
        assert_eq!(
            raw("5"),
            (
                String::new(),
                vec![
                    "Error converting value 5 to type \
                     'RadixDlt.NetworkGateway.GatewayApiSdk.Model.\
                     StateEntityFungiblesPageRequest'. Path '', line 1, position 1."
                        .into()
                ]
            )
        );
        assert_eq!(
            raw("{ }"),
            (
                "address".into(),
                vec![
                    "Required property 'address' not found in JSON. Path '', line 1, position 3."
                        .into()
                ]
            )
        );
        assert_eq!(
            raw("{\n \"cursor\": null\n}").1,
            vec![
                "Required property 'address' not found in JSON. Path '', line 3, position 1."
                    .to_owned()
            ]
        );
        let (status, body) = post_raw(base, "/state/entity/page/non-fungible-vault/ids", "{}");
        assert_eq!(status, 400);
        let paths: Vec<&str> = body["details"]["validation_errors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["path"].as_str())
            .collect();
        assert_eq!(paths, ["address", "vault_address", "resource_address"]);
    });
}

#[test]
fn a_vault_s_ids_are_read_whoever_holds_it_and_odd_id_lists_are_refused() {
    use radix_common::address::AddressBech32Encoder;
    let dir = tempfile::tempdir().unwrap();
    let store = locations_index(dir.path());
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: NodeId| enc.encode(n.as_bytes()).unwrap();
    let stranger = address(node(EntityType::GlobalAccount, 9));
    let other_resource = address(node(EntityType::GlobalNonFungibleResourceManager, 8));
    let resource = address(node(EntityType::GlobalNonFungibleResourceManager, 5));
    let vault = address(node(EntityType::InternalNonFungibleVault, 6));
    let unknown_vault = address(node(EntityType::InternalNonFungibleVault, 66));
    with_server(store, move |base| {
        let route = "/state/entity/page/non-fungible-vault/ids";
        // Asked as another account's and another resource's: the vault's ids all the same,
        // the asked addresses echoed.
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": stranger, "resource_address": other_resource,
                    "vault_address": vault}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["items"], json!(["#6#", "#1#"]));
        assert_eq!(body["address"], stranger.as_str());
        assert_eq!(body["resource_address"], other_resource.as_str());
        // A vault the index does not know: an empty page.
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": stranger, "resource_address": resource,
                    "vault_address": unknown_vault}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 0);

        let location = "/state/non-fungible/location";
        let (status, body) = post_to(
            base,
            location,
            &json!({"resource_address": resource, "non_fungible_ids": null}),
        );
        assert_eq!(status, 400);
        assert_eq!(
            refusal(&body),
            (
                "NonFungibleIds".into(),
                vec!["'Non Fungible Ids' must not be empty.".into()]
            )
        );
        let (status, body) = post_to(
            base,
            location,
            &json!({"resource_address": resource, "non_fungible_ids": ["#1#", 1]}),
        );
        // Newtonsoft reads 1 as the text "1", an id no resource has.
        assert_eq!(status, 200, "{body}");
    });
}

/// The index of [`index`] at 51, where the badge minted #1 at 20, #6 and #3 at 48 (in that
/// order) and #9 at 51.
fn mints_index(dir: &std::path::Path) -> Store {
    use radix_common::data::scrypto::model::NonFungibleLocalId;
    use radix_common::data::scrypto::scrypto_encode;
    use radixd_index_store::nf_mint_order_key;
    let (store, _) = index(dir);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let mut rows = Batch::new(51, 51);
    for (count, (version, place, n)) in
        (1u64..).zip([(20, 0, 1), (48, 0, 6), (48, 1, 3), (51, 0, 9)])
    {
        rows.put(
            Table::NfMintOrder,
            nf_mint_order_key(
                nft.as_bytes(),
                version,
                place,
                &scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap(),
            ),
            u64::to_be_bytes(count).to_vec(),
        );
    }
    store.commit(&rows).unwrap();
    store
}

#[test]
fn a_resource_s_ids_are_paged_in_mint_order_at_any_version_with_a_ledger_state() {
    use radix_common::address::AddressBech32Encoder;
    let dir = tempfile::tempdir().unwrap();
    let store = mints_index(dir.path());
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let resource = address(&node(EntityType::GlobalNonFungibleResourceManager, 5));
    let route = "/state/non-fungible/ids";
    with_server(store, move |base| {
        let ask = |extra: Value| {
            let mut body = json!({"resource_address": resource});
            for (k, v) in extra.as_object().unwrap() {
                body[k] = v.clone();
            }
            post_to(base, route, &body)
        };
        let (status, body) = ask(json!({}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 51);
        assert_eq!(body["resource_address"], resource.as_str());
        assert_eq!(
            body["non_fungible_ids"],
            json!({"total_count": 4, "items": ["#1#", "#6#", "#3#", "#9#"]})
        );
        // Two pages of two, the second at the first's version.
        let (_, first) = ask(json!({"limit_per_page": 2}));
        assert_eq!(first["non_fungible_ids"]["items"], json!(["#1#", "#6#"]));
        let cursor = first["non_fungible_ids"]["next_cursor"].clone();
        assert!(cursor.is_string(), "{first}");
        let (status, second) = ask(
            json!({"limit_per_page": 2, "cursor": cursor, "at_ledger_state": {"state_version": 51}}),
        );
        assert_eq!(status, 200, "{second}");
        assert_eq!(
            second["non_fungible_ids"],
            json!({"total_count": 4, "items": ["#3#", "#9#"]})
        );
        // Earlier versions are read as they were, where the index has their ledger state.
        let (status, body) = ask(json!({"at_ledger_state": {"state_version": 48}}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 48);
        assert_eq!(
            body["non_fungible_ids"],
            json!({"total_count": 3, "items": ["#1#", "#6#", "#3#"]})
        );
        let (_, body) = ask(json!({"at_ledger_state": {"state_version": 47}}));
        assert_eq!(
            body["non_fungible_ids"],
            json!({"total_count": 1, "items": ["#1#"]})
        );
        // Before the index's first round, and past its top: not readable.
        for v in [30, 60] {
            let (status, body) = ask(json!({"at_ledger_state": {"state_version": v}}));
            assert_eq!(status, 400, "{v}: {body}");
        }
    });
}

#[test]
fn the_ids_route_refuses_as_the_gateway_refuses() {
    use radix_common::address::AddressBech32Encoder;
    let dir = tempfile::tempdir().unwrap();
    let store = mints_index(dir.path());
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let resource = address(&node(EntityType::GlobalNonFungibleResourceManager, 5));
    let fungible = address(&node(EntityType::GlobalFungibleResourceManager, 2));
    let route = "/state/non-fungible/ids";
    with_server(store, move |base| {
        let ask = |extra: Value| {
            let mut body = json!({"resource_address": resource});
            for (k, v) in extra.as_object().unwrap() {
                body[k] = v.clone();
            }
            post_to(base, route, &body)
        };
        let (_, first) = ask(json!({"limit_per_page": 2}));
        let cursor = first["non_fungible_ids"]["next_cursor"].clone();
        // The Gateway's checks: a cursor needs a version, a bad cursor, a bad limit, a
        // fungible resource, no resource.
        let (status, body) = ask(json!({"cursor": cursor}));
        assert_eq!((status, refusal(&body).0), (400, "AtLedgerState".into()));
        let (status, _) = ask(json!({"cursor": "zz", "at_ledger_state": {"state_version": 51}}));
        assert_eq!(status, 400);
        let (status, body) = ask(json!({"limit_per_page": 0}));
        assert_eq!((status, refusal(&body).0), (400, "LimitPerPage".into()));
        let (status, body) = post_to(base, route, &json!({"resource_address": fungible}));
        assert_eq!(status, 400);
        assert_eq!(body["details"]["type"], "InvalidEntityError");
        let (status, _) = post_to(base, route, &json!({}));
        assert_eq!(status, 400);
    });
}

#[test]
fn data_answers_with_the_id_type_and_refuses_as_the_gateway_refuses() {
    use radix_common::address::AddressBech32Encoder;
    use radix_common::prelude::*;
    use radixd_index_store::{MINT_PLACE_UNKNOWN, nf_data_key, nf_data_value, nf_mint_value};
    #[derive(ScryptoSbor)]
    struct Badge {
        level: u8,
    }
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = index(dir.path());
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let (type_id, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    let hash = SchemaHash(Hash([7; 32]));
    let mut rows = Batch::new(51, 51);
    rows.put(
        Table::NfIdType,
        nft.as_bytes().to_vec(),
        scrypto_encode(&NonFungibleIdType::Integer).unwrap(),
    );
    rows.put(
        Table::NfDataType,
        nft.as_bytes().to_vec(),
        scrypto_encode(&GenericSubstitution::Local(ScopedTypeId(hash, type_id))).unwrap(),
    );
    rows.put(
        Table::Schema,
        [nft.as_bytes(), &hash.0.0[..]].concat(),
        scrypto_encode(&schema).unwrap(),
    );
    for (n, version, place) in [(1, 20, 0), (7, 48, MINT_PLACE_UNKNOWN)] {
        let id = scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap();
        rows.put(
            Table::NfMint,
            [nft.as_bytes(), &id[..]].concat(),
            nf_mint_value(version, place),
        );
        rows.put(
            Table::NfData,
            nf_data_key(nft.as_bytes(), &id, version),
            nf_data_value(Some(&scrypto_encode(&Badge { level: 3 }).unwrap())),
        );
    }
    store.commit(&rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let resource = address(&nft);
    let fungible = address(&node(EntityType::GlobalFungibleResourceManager, 2));
    let unknown = address(&node(EntityType::GlobalNonFungibleResourceManager, 9));
    let route = "/state/non-fungible/data";
    with_server(store, move |base| {
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": ["#1#", "#7#"]}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["non_fungible_id_type"], "Integer");
        assert_eq!(body["resource_address"], resource.as_str());
        let items = body["non_fungible_ids"].as_array().unwrap();
        assert_eq!(items[0]["non_fungible_id"], "#7#");
        assert_eq!(items[1]["non_fungible_id"], "#1#");
        assert_eq!(items[1]["is_burned"], false);
        assert_eq!(items[1]["last_updated_at_state_version"], 20);
        assert_eq!(items[1]["data"]["programmatic_json"]["type_name"], "Badge");
        // #7's mint is unverified: at 47 its state is not known.
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": ["#7#"],
                    "at_ledger_state": {"state_version": 47}}),
        );
        assert_eq!(status, 400, "{body}");
        assert_eq!(
            body["details"]["validation_errors"][0]["path"],
            "AtLedgerState"
        );
        // #1 alone is known at 47.
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": ["#1#"],
                    "at_ledger_state": {"state_version": 47}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 47);
        // A fungible resource; a resource the index does not hold; no ids.
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": fungible, "non_fungible_ids": ["#1#"]}),
        );
        assert_eq!(
            (status, &body["details"]["type"]),
            (400, &json!("InvalidEntityError"))
        );
        let (status, body) = post_to(
            base,
            route,
            &json!({"resource_address": unknown, "non_fungible_ids": ["#1#"]}),
        );
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["message"], "Entity not found");
        assert_eq!(
            body["details"],
            json!({"type": "EntityNotFoundError", "address": unknown})
        );
        let (status, _) = post_to(
            base,
            route,
            &json!({"resource_address": resource, "non_fungible_ids": []}),
        );
        assert_eq!(status, 400);
    });
}

/// An index holding a key-value store of `u8`s: key 1 holding 10 since 21, key 2 holding 20
/// (locked) since 22; with the store's address, an unknown store's and a fungible's.
fn kv_index(dir: &std::path::Path) -> (Store, String, String, String) {
    use radix_common::address::AddressBech32Encoder;
    use radix_common::prelude::*;
    use radixd_index_store::{kv_entry_value, nf_mint_order_key};
    let (store, _) = index(dir);
    let kv = node(EntityType::InternalKeyValueStore, 5);
    let (type_id, schema) = generate_full_schema_from_single_type::<u8, ScryptoCustomSchema>();
    let hash = SchemaHash(Hash([7; 32]));
    let sub = GenericSubstitution::Local(ScopedTypeId(hash, type_id));
    let mut rows = Batch::new(51, 51);
    rows.put(
        Table::KvType,
        kv.as_bytes().to_vec(),
        scrypto_encode(&(sub.clone(), sub)).unwrap(),
    );
    rows.put(
        Table::Schema,
        [kv.as_bytes(), &hash.0.0[..]].concat(),
        scrypto_encode(&schema).unwrap(),
    );
    for n in [1u8, 2] {
        let k = scrypto_encode(&n).unwrap();
        rows.put(
            Table::KvKeyOrder,
            nf_mint_order_key(kv.as_bytes(), 20 + u64::from(n), 0, &k),
            Vec::new(),
        );
        rows.put(
            Table::KvEntry,
            [
                kv.as_bytes(),
                &k[..],
                &(20 + u64::from(n)).to_be_bytes()[..],
            ]
            .concat(),
            kv_entry_value(Some(&scrypto_encode(&(n * 10)).unwrap()), n == 2),
        );
    }
    rows.put(
        Table::KvCount,
        [kv.as_bytes(), &22u64.to_be_bytes()[..]].concat(),
        2u64.to_be_bytes().to_vec(),
    );
    store.commit(&rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let store_address = address(&kv);
    let unknown = address(&node(EntityType::InternalKeyValueStore, 9));
    let fungible = address(&node(EntityType::GlobalFungibleResourceManager, 2));
    (store, store_address, unknown, fungible)
}

#[test]
fn key_value_store_routes_answer_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, store_address, _, _) = kv_index(dir.path());
    with_server(store, move |base| {
        let keys = "/state/key-value-store/keys";
        let data = "/state/key-value-store/data";
        let (status, body) = post_to(
            base,
            keys,
            &json!({"key_value_store_address": store_address}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["key_value_store_address"], store_address.as_str());
        assert!(body.get("next_cursor").is_none());
        assert_eq!(body["items"][0]["key"]["raw_hex"], "5c0702");
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 22);
        assert_eq!(body["items"][1]["key"]["programmatic_json"]["value"], "1");
        let (status, body) = post_to(
            base,
            keys,
            &json!({"key_value_store_address": store_address, "limit_per_page": 1}),
        );
        assert_eq!(status, 200, "{body}");
        let cursor = body["next_cursor"].as_str().unwrap().to_owned();
        let (status, body) = post_to(
            base,
            keys,
            &json!({"key_value_store_address": store_address, "cursor": cursor,
                    "at_ledger_state": {"state_version": 51}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["key"]["raw_hex"], "5c0701");
        let (status, body) = post_to(
            base,
            data,
            &json!({"key_value_store_address": store_address,
                    "keys": [{"key_hex": "5c0702"}, {"key_hex": "5C0701"}, {"key_hex": "5c0709"},
                             {"key_hex": "5c0702"}]}),
        );
        assert_eq!(status, 200, "{body}");
        let entries = body["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["is_locked"], true);
        assert_eq!(entries[0]["value"]["programmatic_json"]["value"], "20");
        assert_eq!(entries[1]["key"]["raw_hex"], "5c0701");
        assert_eq!(entries[1]["is_locked"], false);
    });
}

#[test]
fn key_value_store_routes_refuse_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, store_address, unknown, fungible) = kv_index(dir.path());
    with_server(store, move |base| {
        let keys = "/state/key-value-store/keys";
        let data = "/state/key-value-store/data";
        // Refusals: unknown store, another kind of entity, the keys' checks.
        for (route, request, code, path, message) in [
            (
                keys,
                json!({"key_value_store_address": unknown}),
                404,
                None,
                "Entity not found",
            ),
            (
                keys,
                json!({"key_value_store_address": fungible}),
                400,
                None,
                "Invalid entity",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": []}),
                400,
                Some("Keys"),
                "'Keys' must not be empty.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": [null]}),
                400,
                Some("Keys[0]"),
                "'Keys' must not be empty.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": [{}]}),
                400,
                Some("Keys[0]"),
                "Either key_hex or key_json must be not empty.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": [{"key_hex": "5c0"}]}),
                400,
                Some("Keys[0].KeyHex"),
                "'Key Hex' must be HEX-encoded value.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address, "keys": [{"key_hex": "zz"}]}),
                400,
                Some("Keys[0].KeyHex"),
                "'Key Hex' must be HEX-encoded value.",
            ),
            (
                data,
                json!({"key_value_store_address": store_address,
                          "keys": vec![json!({"key_hex": "5c0701"}); 101]}),
                400,
                Some("Keys.Count"),
                "'Keys Count' must be less than or equal to '100'.",
            ),
            (
                data,
                json!({"key_value_store_address": unknown, "keys": [{"key_hex": "5c0701"}]}),
                404,
                None,
                "Entity not found",
            ),
        ] {
            let (status, body) = post_to(base, route, &request);
            assert_eq!(status, code, "{request} {body}");
            match path {
                None => assert_eq!(body["message"], message, "{body}"),
                Some(path) => {
                    let error = &body["details"]["validation_errors"][0];
                    assert_eq!(error["path"], path, "{body}");
                    assert_eq!(error["errors"][0], message, "{body}");
                }
            }
        }
        // key_json: read as the Gateway's SDK reads it and encoded as its toolkit does; a
        // key the toolkit cannot encode is left out unreported, a shape error refused.
        let (status, body) = post_to(
            base,
            data,
            &json!({"key_value_store_address": store_address,
                    "keys": [{"key_json": {"kind": "U8", "value": "1"}},
                             {"key_json": {"Kind": "U8", "Value": 2}},
                             {"key_json": {"kind": "u8", "value": "9"}},
                             {"key_json": {"kind": "U8", "value": "x"}},
                             {"key_json": {"kind": "U16", "value": "1"}}]}),
        );
        assert_eq!(status, 200, "{body}");
        let found: Vec<_> = body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["key"]["raw_hex"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(found, ["5c0701", "5c0702"]);
        let (status, body) = post_to(
            base,
            data,
            &json!({"key_value_store_address": store_address,
                    "keys": [{"key_json": {"kind": "U8"}}]}),
        );
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["details"]["validation_errors"][0]["path"], "value");
    });
}

/// An index (see [`index`]) holding an account created at 21 with metadata `name` "N" since 21
/// and `description` "D" (locked) since 22, and one created at 51; with their addresses, an
/// unknown resource's and a pre-allocated account's.
fn metadata_index(dir: &std::path::Path) -> (Store, [String; 4]) {
    metadata_index_with(dir, |_| {})
}

/// [`metadata_index`] with `more` rows in its batch.
fn metadata_index_with(
    dir: &std::path::Path,
    more: impl FnOnce(&mut Batch),
) -> (Store, [String; 4]) {
    use radix_common::address::AddressBech32Encoder;
    use radix_common::prelude::*;
    use radix_engine_interface::object_modules::metadata::MetadataValue;
    use radixd_index_store::{kv_entry_value, nf_mint_order_key};
    let (store, _) = index(dir);
    let account = node(EntityType::GlobalAccount, 7);
    let late = node(EntityType::GlobalAccount, 8);
    let mut rows = Batch::new(51, 51);
    for (entity, created) in [(account, 21u64), (late, 51)] {
        rows.put(
            Table::GlobalEntity,
            entity.as_bytes().to_vec(),
            created.to_be_bytes().to_vec(),
        );
    }
    for (name, text, version) in [("name", "N", 21u64), ("description", "D", 22)] {
        let k = scrypto_encode(&name.to_string()).unwrap();
        rows.put(
            Table::MetadataKeyOrder,
            nf_mint_order_key(account.as_bytes(), version, 0, &k),
            Vec::new(),
        );
        let value = scrypto_encode(&MetadataValue::String(text.into())).unwrap();
        rows.put(
            Table::MetadataEntry,
            [account.as_bytes(), &k[..], &version.to_be_bytes()[..]].concat(),
            kv_entry_value(Some(&value), version == 22),
        );
    }
    rows.put(
        Table::MetadataCount,
        [account.as_bytes(), &22u64.to_be_bytes()[..]].concat(),
        2u64.to_be_bytes().to_vec(),
    );
    more(&mut rows);
    store.commit(&rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let pre_allocated = node(EntityType::GlobalPreallocatedSecp256k1Account, 9);
    (
        store,
        [
            address(&account),
            address(&late),
            address(&node(EntityType::GlobalFungibleResourceManager, 9)),
            address(&pre_allocated),
        ],
    )
}

#[test]
fn the_metadata_route_answers_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, ..]) = metadata_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/page/metadata";
        let (status, body) = post_to(base, route, &json!({"address": account}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["address"], account.as_str());
        assert!(body.get("next_cursor").is_none());
        assert_eq!(body["items"][0]["key"], "description");
        assert_eq!(body["items"][0]["is_locked"], true);
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 22);
        assert_eq!(
            body["items"][0]["value"]["typed"],
            json!({"type": "String", "value": "D"})
        );
        assert_eq!(body["items"][1]["key"], "name");
        // A page of one, then the rest by its cursor at a fixed version.
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": account, "limit_per_page": 1}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        let cursor = body["next_cursor"].as_str().unwrap().to_owned();
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": account, "cursor": cursor,
                    "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["key"], "name");
        assert_eq!(body["ledger_state"]["state_version"], 50);
    });
}

#[test]
fn the_metadata_route_finds_entities_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [_, late, _, pre_allocated]) = metadata_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/page/metadata";
        // An entity created at 51 exists then, not at 50.
        let (status, body) = post_to(base, route, &json!({"address": late}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            (body["total_count"].clone(), body["items"].clone()),
            (json!(0), json!([]))
        );
        let (status, body) = post_to(
            base,
            route,
            &json!({"address": late, "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 404, "{body}");
        // A pre-allocated account off the ledger: its owner keys and badge.
        let (status, body) = post_to(base, route, &json!({"address": pre_allocated}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["items"][0]["key"], "owner_keys");
        assert_eq!(body["items"][1]["key"], "owner_badge");
        assert_eq!(body["items"][1]["last_updated_at_state_version"], 0);
    });
}

#[test]
fn the_metadata_route_refuses_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, _, unknown, _]) = metadata_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/page/metadata";
        for (request, code, path, message) in [
            (json!({"address": unknown}), 404, None, "Entity not found"),
            (json!({}), 400, None, ""),
            (
                json!({"address": account, "limit_per_page": 0}),
                400,
                Some("LimitPerPage"),
                "'Limit Per Page' must be greater than '0'.",
            ),
            (
                json!({"address": account, "cursor": "zz",
                       "at_ledger_state": {"state_version": 50}}),
                400,
                Some("Cursor"),
                "'Cursor' must be Base64-encoded value.",
            ),
            (
                json!({"address": account, "cursor": "AAAA"}),
                400,
                Some("AtLedgerState"),
                "AtLedgerState.StateVersion is required if cursor is provided",
            ),
            (
                json!({"address": "account_tdx_2_1nope"}),
                400,
                Some("Address"),
                "",
            ),
            (
                json!({"address": account, "at_ledger_state": {"state_version": 99}}),
                400,
                Some("?"),
                "State version is beyond the end of the known ledger",
            ),
        ] {
            let (status, body) = post_to(base, route, &request);
            assert_eq!(status, code, "{request} {body}");
            match path {
                None if !message.is_empty() => assert_eq!(body["message"], message, "{body}"),
                None => {}
                Some(path) => {
                    let error = &body["details"]["validation_errors"][0];
                    assert_eq!(error["path"], path, "{body}");
                    if !message.is_empty() {
                        assert_eq!(error["errors"][0], message, "{body}");
                    }
                }
            }
        }
        // The limit is capped at 100, as the Gateway's page size.
        let (status, _) = post_to(
            base,
            route,
            &json!({"address": account, "limit_per_page": 100_000}),
        );
        assert_eq!(status, 200);
    });
}

/// [`metadata_index`] with the vault-holding account of [`index`] created at 3: (store,
/// [that account, the account with metadata, an unknown resource, a pre-allocated account, an
/// account created at 51]).
fn details_index(dir: &std::path::Path) -> (Store, [String; 5]) {
    let (store, [named, late, unknown, pre_allocated]) = metadata_index(dir);
    let holder = node(EntityType::GlobalAccount, 1);
    let mut rows = Batch::new(52, 52);
    rows.put(
        Table::GlobalEntity,
        holder.as_bytes().to_vec(),
        3u64.to_be_bytes().to_vec(),
    );
    store.commit(&rows).unwrap();
    let enc = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let holder = enc.encode(holder.as_bytes()).unwrap();
    (store, [holder, named, unknown, pre_allocated, late])
}

#[test]
fn the_details_route_answers_each_entity_once_in_the_gateway_s_order() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [holder, named, unknown, pre_allocated, late]) = details_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/details";
        let (status, body) = post_to(
            base,
            route,
            &json!({"addresses": [unknown, pre_allocated, named, holder, named],
                    "aggregation_level": "Vault",
                    "opt_ins": {"explicit_metadata": ["name", "symbol", "name"],
                                "non_fungible_include_nfids": true}}),
        );
        assert_eq!(status, 200, "{body}");
        let items = body["items"].as_array().unwrap();
        // Entities on the ledger in address order, then the pre-allocated one; the unknown
        // resource is left out.
        let mut held = [holder.clone(), named.clone()];
        held.sort();
        let order: Vec<_> = items.iter().map(|i| i["address"].clone()).collect();
        assert_eq!(
            order,
            [json!(held[0]), json!(held[1]), json!(pre_allocated)]
        );
        let by = |a: &str| items.iter().find(|i| i["address"] == a).unwrap().clone();
        check_detail_items(&by(&named), &by(&holder), &by(&pre_allocated));
        // An entity created after the version asked is left out; without explicit keys,
        // `explicit_metadata` is left out.
        let (status, body) = post_to(
            base,
            route,
            &json!({"addresses": [late], "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"], json!([]));
        let (status, body) = post_to(base, route, &json!({"addresses": [holder]}));
        assert_eq!(status, 200, "{body}");
        assert!(body["items"][0].get("explicit_metadata").is_none());
        assert_eq!(
            body["items"][0]["fungible_resources"]["items"][0]["aggregation_level"],
            "Global"
        );
    });
}

fn check_detail_items(named: &Value, holder: &Value, pre: &Value) {
    assert_eq!(named["metadata"]["total_count"], 2);
    assert_eq!(named["explicit_metadata"]["total_count"], 1);
    assert_eq!(named["explicit_metadata"]["items"][0]["key"], "name");
    assert_eq!(
        named["fungible_resources"],
        json!({"total_count": 0, "items": []})
    );
    assert!(named.get("details").is_none());
    let fungible = &holder["fungible_resources"]["items"][0];
    assert_eq!(fungible["aggregation_level"], "Vault");
    assert_eq!(fungible["vaults"]["items"][0]["amount"], "1.5");
    assert_eq!(
        fungible["explicit_metadata"],
        json!({"total_count": 0, "items": []})
    );
    let nf = &holder["non_fungible_resources"]["items"][0];
    assert_eq!(nf["vaults"]["items"][0]["items"], json!(["#6#", "#1#"]));
    assert_eq!(pre["metadata"]["total_count"], 2);
    assert_eq!(
        pre["explicit_metadata"],
        json!({"total_count": 0, "items": []})
    );
    assert_eq!(pre["details"]["blueprint_name"], "Account");
    assert_eq!(
        pre["non_fungible_resources"],
        json!({"total_count": 0, "items": []})
    );
}

#[test]
fn the_details_route_refuses_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [holder, ..]) = details_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/entity/details";
        let keys: Vec<String> = (0..21).map(|i| format!("k{i}")).collect();
        let long = "x".repeat(101);
        for (request, path, message) in [
            (
                json!({"addresses": []}),
                "Addresses",
                "'Addresses' must not be empty.",
            ),
            (
                json!({"addresses": null}),
                "Addresses",
                "'Addresses' must not be empty.",
            ),
            (
                json!({"addresses": vec![holder.clone(); 21]}),
                "Addresses.Count",
                "'Addresses Count' must be less than or equal to '20'.",
            ),
            (
                json!({"addresses": [holder, "nope"]}),
                "Addresses[1]",
                "'Addresses[1]' must be a valid Bech32M-encoded RadixAddress.",
            ),
            (
                json!({"addresses": [holder], "opt_ins": {"explicit_metadata": keys}}),
                "OptIns.ExplicitMetadata",
                "Maximum 20 explicit metadata properties are allowed.",
            ),
            (
                json!({"addresses": [holder], "opt_ins": {"explicit_metadata": ["a", " "]}}),
                "OptIns.ExplicitMetadata[1]",
                "'Explicit Metadata' must not be empty.",
            ),
            (
                json!({"addresses": [holder], "opt_ins": {"explicit_metadata": [long]}}),
                "OptIns.ExplicitMetadata[0]",
                "The length of 'Explicit Metadata' must be 100 characters or fewer. You entered \
                 101 characters.",
            ),
        ] {
            let (status, body) = post_to(base, route, &request);
            assert_eq!(status, 400, "{request} {body}");
            let error = &body["details"]["validation_errors"][0];
            assert_eq!(error["path"], path, "{body}");
            assert_eq!(error["errors"][0], message, "{body}");
        }
        let (status, body) = post_to(base, route, &json!({}));
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["details"]["validation_errors"][0]["path"], "addresses");
    });
}

/// [`metadata_index`] with resource preferences on the account created at 21 (two resources
/// written together at 22, the first again at 23) and a non-fungible badge as its authorized
/// depositor at 22; and a resource that exists: (store, [the account, the account created at
/// 51, an unknown resource, a pre-allocated account, the resource, a pre-allocated identity]).
fn rules_index(dir: &std::path::Path) -> (Store, [String; 6]) {
    use radix_common::address::AddressBech32Encoder;
    use radix_common::prelude::*;
    use radix_engine_interface::blueprints::account::ResourcePreference;
    use radix_engine_interface::blueprints::resource::ResourceOrNonFungible;
    use radixd_index_store::{kv_entry_value, nf_mint_order_key};
    let account = node(EntityType::GlobalAccount, 7);
    let resource = node(EntityType::GlobalFungibleResourceManager, 11);
    let nf = node(EntityType::GlobalNonFungibleResourceManager, 12);
    let (store, [named, late, unknown, pre_allocated]) = metadata_index_with(dir, |rows| {
        rows.put(
            Table::GlobalEntity,
            resource.as_bytes().to_vec(),
            3u64.to_be_bytes().to_vec(),
        );
        let preference = |n: u32| {
            scrypto_encode(&ResourceAddress::new_or_panic(
                node(EntityType::GlobalFungibleResourceManager, n).0,
            ))
            .unwrap()
        };
        let allowed = scrypto_encode(&ResourcePreference::Allowed).unwrap();
        let disallowed = scrypto_encode(&ResourcePreference::Disallowed).unwrap();
        for (k, version, place, value) in [
            (preference(20), 22u64, 0u32, &allowed),
            (preference(21), 22, 1, &disallowed),
            (preference(20), 23, 0, &disallowed),
        ] {
            rows.put(
                Table::ResourcePreferenceOrder,
                nf_mint_order_key(account.as_bytes(), version, place, &k),
                Vec::new(),
            );
            rows.put(
                Table::ResourcePreferenceEntry,
                [account.as_bytes(), &k[..], &version.to_be_bytes()[..]].concat(),
                kv_entry_value(Some(value), false),
            );
        }
        let badge = scrypto_encode(&ResourceOrNonFungible::NonFungible(
            NonFungibleGlobalId::new(
                ResourceAddress::new_or_panic(nf.0),
                NonFungibleLocalId::string("b").unwrap(),
            ),
        ))
        .unwrap();
        rows.put(
            Table::AuthorizedDepositorOrder,
            nf_mint_order_key(account.as_bytes(), 22, 2, &badge),
            Vec::new(),
        );
        rows.put(
            Table::AuthorizedDepositorEntry,
            [account.as_bytes(), &badge[..], &22u64.to_be_bytes()[..]].concat(),
            kv_entry_value(Some(&scrypto_encode(&()).unwrap()), false),
        );
    });
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    (
        store,
        [
            named,
            late,
            unknown,
            pre_allocated,
            address(&resource),
            address(&node(EntityType::GlobalPreallocatedEd25519Identity, 13)),
        ],
    )
}

#[test]
fn the_resource_preferences_route_answers_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, ..]) = rules_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/account/page/resource-preferences";
        let (status, body) = post_to(base, route, &json!({"account_address": account}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 2);
        assert_eq!(body["account_address"], account.as_str());
        assert_eq!(body["ledger_state"]["state_version"], 51);
        assert!(body.get("next_cursor").is_none());
        let rules: Vec<_> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (
                    i["resource_preference_rule"].clone(),
                    i["last_updated_at_state_version"].clone(),
                )
            })
            .collect();
        assert_eq!(
            rules,
            vec![
                (json!("Disallowed"), json!(23)),
                (json!("Disallowed"), json!(22))
            ]
        );
        // A page of one, then the next by its offset cursor.
        let (status, body) = post_to(
            base,
            route,
            &json!({"account_address": account, "limit_per_page": 1}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        let cursor = body["next_cursor"].as_str().unwrap().to_owned();
        assert_eq!(cursor, "eyJvIjoxfQ==");
        let (status, body) = post_to(
            base,
            route,
            &json!({"account_address": account, "cursor": cursor, "limit_per_page": 1,
                    "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["items"][0]["last_updated_at_state_version"], 22);
        assert!(body.get("next_cursor").is_none());
        // Past the last entry: nothing, and a count of 0 as the Gateway gives.
        let (status, body) = post_to(
            base,
            route,
            &json!({"account_address": account, "cursor": "eyJvIjo1fQ==",
                    "at_ledger_state": {"state_version": 50}}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            (body["total_count"].clone(), body["items"].clone()),
            (json!(0), json!([]))
        );
    });
}

#[test]
fn the_authorized_depositors_route_answers_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, late, _, pre_allocated, ..]) = rules_index(dir.path());
    with_server(store, move |base| {
        let route = "/state/account/page/authorized-depositors";
        let (status, body) = post_to(base, route, &json!({"account_address": account}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["total_count"], 1);
        assert_eq!(body["items"][0]["badge_type"], "NonFungibleBadge");
        assert_eq!(body["items"][0]["non_fungible_id"], "<b>");
        // An account created later, and a pre-allocated one off the ledger: none.
        for address in [&late, &pre_allocated] {
            let (status, body) = post_to(base, route, &json!({"account_address": address}));
            assert_eq!(status, 200, "{body}");
            assert_eq!(
                (body["total_count"].clone(), body["items"].clone()),
                (json!(0), json!([]))
            );
        }
    });
}

#[test]
fn the_account_rules_routes_refuse_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, [account, late, unknown, _, resource, identity]) = rules_index(dir.path());
    with_server(store, move |base| {
        for route in [
            "/state/account/page/resource-preferences",
            "/state/account/page/authorized-depositors",
        ] {
            for (request, code, path, message) in [
                (
                    json!({"account_address": unknown}),
                    404,
                    None,
                    "Entity not found",
                ),
                (
                    json!({"account_address": resource}),
                    400,
                    None,
                    "Invalid entity",
                ),
                (
                    json!({"account_address": identity}),
                    400,
                    None,
                    "Invalid entity",
                ),
                (
                    json!({"account_address": late, "at_ledger_state": {"state_version": 50}}),
                    404,
                    None,
                    "Entity not found",
                ),
                (json!({}), 400, Some("account_address"), ""),
                (
                    json!({"account_address": account, "limit_per_page": 0}),
                    400,
                    Some("LimitPerPage"),
                    "'Limit Per Page' must be greater than '0'.",
                ),
                (
                    json!({"account_address": account, "cursor": "zz",
                           "at_ledger_state": {"state_version": 50}}),
                    400,
                    Some("Cursor"),
                    "'Cursor' must be Base64-encoded value.",
                ),
                (
                    json!({"account_address": account, "cursor": "eyJvIjoxfQ=="}),
                    400,
                    Some("AtLedgerState"),
                    "AtLedgerState.StateVersion is required if cursor is provided",
                ),
                (
                    json!({"account_address": "account_tdx_2_1nope"}),
                    400,
                    Some("AccountAddress"),
                    "'AccountAddress' must be a valid Bech32M-encoded RadixAddress.",
                ),
            ] {
                let (status, body) = post_to(base, route, &request);
                assert_eq!(status, code, "{route} {request} {body}");
                match path {
                    None => assert_eq!(body["message"], message, "{body}"),
                    Some(path) => {
                        let error = &body["details"]["validation_errors"][0];
                        assert_eq!(error["path"], path, "{body}");
                        if !message.is_empty() {
                            assert_eq!(error["errors"][0], message, "{body}");
                        }
                    }
                }
            }
            // Base64 that is not an offset cursor reads as the first page.
            let (status, body) = post_to(
                base,
                route,
                &json!({"account_address": account, "cursor": "AAAA",
                        "at_ledger_state": {"state_version": 50}}),
            );
            assert_eq!(status, 200, "{body}");
        }
    });
}
