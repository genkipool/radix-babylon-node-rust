use super::*;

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

/// An internal vault's details: its resource, count of ids and, only when asked, its ids
/// newest first; its parent, owner and global ancestor are the account holding it.
#[test]
fn an_internal_vault_answers_its_details_and_ancestors() {
    let dir = tempfile::tempdir().unwrap();
    let (store, account) = index(dir.path());
    let (holder, nft) = (
        node(EntityType::GlobalAccount, 1),
        node(EntityType::GlobalNonFungibleResourceManager, 5),
    );
    let nf_vault = node(EntityType::InternalNonFungibleVault, 6);
    let mut rows = Batch::new(51, 51);
    rows.put(
        Table::Parent,
        nf_vault.as_bytes().to_vec(),
        [holder.as_bytes(), &[64u8][..]].concat(),
    );
    rows.put(
        Table::VaultResource,
        nf_vault.as_bytes().to_vec(),
        nft.as_bytes().to_vec(),
    );
    store.commit(&rows).unwrap();
    let enc = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let (vault, nft) = (
        enc.encode(nf_vault.as_bytes()).unwrap(),
        enc.encode(nft.as_bytes()).unwrap(),
    );
    with_server(store, move |base| {
        for ids in [true, false] {
            let (status, body) = post_to(
                base,
                "/state/entity/details",
                &json!({"addresses": [vault],
                        "opt_ins": {"non_fungible_include_nfids": ids, "ancestor_identities": true}}),
            );
            assert_eq!(status, 200, "{body}");
            let item = &body["items"][0];
            let mut balance = json!({"total_count": 2, "vault_address": vault,
                                     "last_updated_at_state_version": 30});
            if ids {
                balance["items"] = json!(["#6#", "#1#"]);
            }
            assert_eq!(
                item["details"],
                json!({"resource_address": nft, "balance": balance, "type": "NonFungibleVault"})
            );
            assert_eq!(
                item["ancestor_identities"],
                json!({"parent_address": account, "owner_address": account,
                       "global_address": account})
            );
        }
    });
}

/// A vault under a component under an account: its owner is the component, the nearest ancestor
/// that is not a key-value store, not the account above it.
#[test]
fn the_owner_is_the_nearest_ancestor() {
    let dir = tempfile::tempdir().unwrap();
    let store = locations_index(dir.path());
    let vault = node(EntityType::InternalNonFungibleVault, 6);
    let component = node(EntityType::InternalGenericComponent, 7);
    let account = node(EntityType::GlobalAccount, 1);
    let found = crate::details::ancestors(&store.view(), &vault).unwrap();
    assert_eq!(found, Some((component, component, account)));
    assert_eq!(
        crate::details::ancestors(&store.view(), &account).unwrap(),
        None
    );
}
