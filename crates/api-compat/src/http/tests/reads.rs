use super::*;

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
    rows.delete(Table::Checkpoint, b"seeded_at".to_vec());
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
        versioned_key(gone.as_bytes(), 35),
        three.to_vec(),
    );
    rows.put(
        Table::VaultHistory,
        versioned_key(gone.as_bytes(), 51),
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
