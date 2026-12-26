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
    versioned_key,
};
use radixd_indexer::seed_end;
use radixd_ledger_types::{LedgerHashes, RoundInfo};
use serde_json::{Value, json};

use super::{ApiState, router};

mod address_edges;
mod bad_rows;
mod committed_details;
mod deposit_check;
mod details;
mod failures;
mod fixture;
mod ids;
mod implicit_requirements;
mod kv;
mod left_ids;
mod locations;
mod metadata;
mod odd_requests;
mod previews;
mod reads;
mod resource_holders;
mod resources;
mod role_requirements;
mod rules;
mod status;
mod subintent_status;
mod submit;
mod tip;
mod tx_stream;
mod uptime;
mod validators;
mod while_following;
pub(super) use radixd_ledger_types::test_support::test_node_be as node;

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

/// An index at version 50 in epoch 9, round 4 (seeded at 47, its round's start), with
/// one account holding 1.5 of one resource (vault created at 12, written at 40) and a
/// transaction at 45 that changed the balances of a second account.
pub(super) fn index(dir: &std::path::Path) -> (Store, String) {
    let store = Store::open(dir, false).unwrap();
    let account = node(EntityType::GlobalAccount, 1);
    let resource = node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let mut rows = Batch::new(1, 46);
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
        .commit(&seed_end(47, 45, &roots, (47, &round)).unwrap())
        .unwrap();
    store.commit(&Batch::new(48, 50)).unwrap();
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
    store: impl Into<Arc<Store>>,
    max_lag: Option<std::time::Duration>,
    now_ms: fn() -> i64,
    node_tip: Option<Arc<super::NodeTip>>,
    client: impl FnOnce(&str) + Send + 'static,
) {
    let network = NetworkDefinition::stokenet();
    serve(store, network, max_lag, now_ms, node_tip, client);
}

/// [`with_server`] on `network`.
fn with_server_on(
    store: Store,
    network: NetworkDefinition,
    client: impl FnOnce(&str) + Send + 'static,
) {
    serve(store, network, None, || 0, None, client);
}

fn serve(
    store: impl Into<Arc<Store>>,
    network: NetworkDefinition,
    max_lag: Option<std::time::Duration>,
    now_ms: fn() -> i64,
    node_tip: Option<Arc<super::NodeTip>>,
    client: impl FnOnce(&str) + Send + 'static,
) {
    let store = store.into();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = router(Arc::new(ApiState {
            store,
            network,
            max_lag,
            now_ms,
            node_tip,
            node: None,
            genesis_end: std::sync::OnceLock::new(),
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        tokio::task::spawn_blocking(move || client(&base))
            .await
            .unwrap();
        server.abort();
    });
}

/// `route` answers 500, saying the index does not read.
fn refused_as_unreadable(store: Store, route: &'static str, request: &Value) {
    let request = request.clone();
    with_server(store, move |base| {
        let (status, body) = post_to(base, route, &request);
        assert_eq!(status, 500, "{body}");
        assert_eq!(
            body["message"], "Internal server error: the index does not read",
            "{body}"
        );
    });
}

fn post(base: &str, body: &Value) -> (u16, Value) {
    post_to(base, "/state/entity/page/fungibles", body)
}

pub(in crate::http) fn post_to(base: &str, route: &str, body: &Value) -> (u16, Value) {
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
    json!({"address": address, field: v})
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
    use radixd_index_store::{first_seen_order_key, kv_entry_value};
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
            first_seen_order_key(account.as_bytes(), version, 0, &k),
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
