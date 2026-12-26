//! Vaults that many ids have left: an answer reads at most as many of their rows as the
//! Gateway does (`MaxDefinitionsLookupLimit`, shared by the vaults it lists ids of), and its
//! cursor goes on from there.

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::scrypto_encode;
use radix_common::math::Decimal;
use radix_common::prelude::NonFungibleLocalId;

use super::*;

/// The ids that left the second vault: more than half of what an answer reads, less than all.
const LEFT: u32 = 30_000;

/// Gives the account of [`index`] a vault of its badge, the `order`th created at 21: it holds
/// `#id#`, and after it came `left` ids that all left.
fn put_vault(rows: &mut Batch, vault: &NodeId, order: u32, (id, left): (u64, u32)) {
    let owner = node(EntityType::GlobalAccount, 1);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 5);
    rows.put(
        Table::EntityVault,
        [owner.as_bytes(), badge.as_bytes(), vault.as_bytes()].concat(),
        entity_vault_value(21, order),
    );
    rows.put(
        Table::VaultBalance,
        vault.as_bytes().to_vec(),
        vault_balance_value(Decimal::ONE.attos().to_le_bytes(), 40),
    );
    let mut put_id = |first, place, held, n: u64| {
        rows.put(
            Table::NfOrder,
            nf_order_key(vault.as_bytes(), first, place),
            nf_order_value(
                held,
                &scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap(),
            ),
        );
    };
    put_id(21, 0, true, id);
    for place in 0..left {
        put_id(40, place, false, 100 + u64::from(place));
    }
}

/// The index of [`index`], where the account has a second vault of the badge: it holds #7, and
/// after it came [`LEFT`] ids that all left.
fn index_with_left_ids(dir: &std::path::Path) -> (Store, String) {
    let (store, account) = index(dir);
    let owner = node(EntityType::GlobalAccount, 1);
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let vault = node(EntityType::InternalNonFungibleVault, 7);
    let mut rows = Batch::new(51, 51);
    put_vault(&mut rows, &vault, 0, (7, LEFT));
    for vault in [node(EntityType::InternalNonFungibleVault, 6), vault] {
        let parent = [owner.as_bytes(), &[64][..]].concat();
        rows.put(Table::Parent, vault.as_bytes().to_vec(), parent);
        let resource = badge.as_bytes().to_vec();
        rows.put(Table::VaultResource, vault.as_bytes().to_vec(), resource);
    }
    store.commit(&rows).unwrap();
    (store, account)
}

#[test]
fn an_answer_reads_a_bounded_number_of_ids_that_left_and_its_cursor_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let (store, account) = index_with_left_ids(dir.path());
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let address = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let badge = address(&node(EntityType::GlobalNonFungibleResourceManager, 5));
    let first = address(&node(EntityType::InternalNonFungibleVault, 6));
    let second = address(&node(EntityType::InternalNonFungibleVault, 7));
    with_server(store, move |base| {
        let ids = |vault: &str, cursor: &Value| {
            let body = json!({
                "address": account, "resource_address": badge, "vault_address": vault,
                "cursor": cursor, "at_ledger_state": {"state_version": 51},
            });
            let route = "/state/entity/page/non-fungible-vault/ids";
            let (status, body) = post_to(base, route, &body);
            assert_eq!(status, 200, "{body}");
            body
        };
        // Alone, the second vault is read whole.
        let whole = ids(&second, &Value::Null);
        assert_eq!(whole["items"], json!(["#7#"]));
        assert_eq!(whole.get("next_cursor"), None, "{}", whole["next_cursor"]);

        // With another vault in the answer each has half: the first is read whole, the
        // second's page stops before the id it holds, with a cursor that reaches it.
        let halves = |vaults: &Value| {
            assert_eq!(vaults[0]["vault_address"], second.as_str());
            assert_eq!(vaults[0]["total_count"], 1);
            assert_eq!(vaults[0]["items"], json!([]));
            let rest = ids(&second, &vaults[0]["next_cursor"]);
            assert_eq!(rest["items"], json!(["#7#"]));
            assert_eq!(vaults[1]["vault_address"], first.as_str());
            assert_eq!(vaults[1]["items"], json!(["#6#", "#1#"]));
            assert_eq!(vaults[1].get("next_cursor"), None);
        };
        let opt_ins = json!({"non_fungible_include_nfids": true});
        let (status, page) = post_to(
            base,
            "/state/entity/page/non-fungible-vaults",
            &json!({"address": account, "resource_address": badge, "opt_ins": opt_ins}),
        );
        assert_eq!(status, 200, "{page}");
        halves(&page["items"]);
        let (status, page) = post_to(
            base,
            "/state/entity/page/non-fungibles",
            &json!({"address": account, "aggregation_level": "Vault", "opt_ins": opt_ins}),
        );
        assert_eq!(status, 200, "{page}");
        halves(&page["items"][0]["vaults"]["items"]);

        // Details share it among every vault of the answer, those asked by address too.
        let details = |addresses: Value| {
            let (status, body) = post_to(
                base,
                "/state/entity/details",
                &json!({"addresses": addresses, "aggregation_level": "Vault", "opt_ins": opt_ins}),
            );
            assert_eq!(status, 200, "{body}");
            body["items"].clone()
        };
        let of_vault = |items: &Value, vault: &str| {
            let item = items
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["address"] == vault);
            item.unwrap()["details"]["balance"].clone()
        };
        let items = details(json!([account]));
        halves(&items[0]["non_fungible_resources"]["items"][0]["vaults"]["items"]);
        let alone = of_vault(&details(json!([second])), &second);
        assert_eq!(alone["items"], json!(["#7#"]));
        let both = of_vault(&details(json!([first, second])), &second);
        assert_eq!(both["items"], json!([]));
        assert!(both["next_cursor"].is_string(), "{both}");
    });
}

/// A full page of vaults with more to come: the row that only tells so has its part of the read
/// too. Each vault gets 50 000 / 101 = 495 entries, not the 500 of a hundred vaults.
#[test]
fn the_row_that_tells_there_are_more_vaults_has_its_part_of_the_read() {
    let dir = tempfile::tempdir().unwrap();
    let (store, account) = index(dir.path());
    let mut rows = Batch::new(51, 51);
    // With the one of `index`, 101. The two newest: their id is the last read, and one past it.
    for order in 0..100 {
        let vault = node(EntityType::InternalNonFungibleVault, 100 + order);
        let left = match order {
            99 => 494,
            98 => 495,
            _ => 0,
        };
        put_vault(&mut rows, &vault, order, (7, left));
    }
    store.commit(&rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let badge = node(EntityType::GlobalNonFungibleResourceManager, 5);
    let badge = enc.encode(badge.as_bytes()).unwrap();
    with_server(store, move |base| {
        let (status, page) = post_to(
            base,
            "/state/entity/page/non-fungible-vaults",
            &json!({
                "address": account, "resource_address": badge,
                "opt_ins": {"non_fungible_include_nfids": true},
            }),
        );
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["items"].as_array().unwrap().len(), 100);
        assert!(page["next_cursor"].is_string(), "{}", page["next_cursor"]);
        assert_eq!(page["items"][0]["items"], json!(["#7#"]));
        assert_eq!(page["items"][1]["items"], json!([]));
        assert!(page["items"][1]["next_cursor"].is_string());
    });
}
