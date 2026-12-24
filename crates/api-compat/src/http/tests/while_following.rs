//! Answers at the top while the follower commits: a version committed after a request read its
//! ledger state, and before it reads its rows, must not show in the answer.

use std::sync::OnceLock;

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::scrypto_encode;
use radix_common::math::Decimal;
use radix_common::prelude::NonFungibleLocalId;
use radixd_index_store::{Rows, nf_location_value, node_entry_key};

use super::*;

static STORE: OnceLock<Arc<Store>> = OnceLock::new();

/// A clock that commits one more version each time it is read. The API reads it for the lag
/// check: after the ledger state, before the rows.
fn commits_one_more() -> i64 {
    let store = STORE.get().unwrap();
    write(store, store.cursor().unwrap().unwrap() + 1);
    ROUND_MS
}

/// Version `v`: the fungible vault's balance becomes `v`, and #1 is seen moving into its vault.
fn write(store: &Store, v: u64) {
    let vault = node(EntityType::InternalFungibleVault, 3);
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let nf_vault = node(EntityType::InternalNonFungibleVault, 6);
    let id = scrypto_encode(&NonFungibleLocalId::integer(1)).unwrap();
    let mut rows = Batch::new(v, v);
    rows.put(
        Table::VaultBalance,
        vault.as_bytes().to_vec(),
        vault_balance_value(Decimal::from(v).attos().to_le_bytes(), v),
    );
    rows.put(
        Table::NfLocation,
        node_entry_key(nft.as_bytes(), &id),
        nf_location_value(v, Some(nf_vault.as_bytes())),
    );
    store.commit(&rows).unwrap();
}

#[test]
fn an_answer_at_the_top_is_of_one_version_while_the_index_moves_on() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(locations_index(dir.path()));
    write(&store, 52);
    STORE.set(store.clone()).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let account = enc
        .encode(node(EntityType::GlobalAccount, 1).as_bytes())
        .unwrap();
    let nft = enc
        .encode(node(EntityType::GlobalNonFungibleResourceManager, 5).as_bytes())
        .unwrap();
    let lag = Some(std::time::Duration::from_secs(30));
    with_server_at(store, lag, commits_one_more, None, move |base| {
        let (status, body) = post_to(
            base,
            "/state/entity/details",
            &json!({"addresses": [account]}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 52);
        let held = &body["items"][0]["fungible_resources"]["items"][0];
        assert_eq!(held["amount"], "52");
        assert_eq!(held["last_updated_at_state_version"], 52);

        let (status, body) = post_to(base, FUNGIBLES, &json!({"address": account}));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 53);
        assert_eq!(body["items"][0]["amount"], "53");

        let (status, body) = post_to(
            base,
            "/state/non-fungible/location",
            &json!({"resource_address": nft, "non_fungible_ids": ["#1#"]}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 54);
        assert_eq!(
            body["non_fungible_ids"][0]["last_updated_at_state_version"],
            54
        );
    });
}
