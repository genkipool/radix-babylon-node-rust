use super::*;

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
