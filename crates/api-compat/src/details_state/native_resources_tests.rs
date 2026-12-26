#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::BTreeMap;

use radix_common::data::scrypto::model::Own;
use radix_common::data::scrypto::scrypto_encode;
use radix_common::math::I192;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::{GlobalAddress, Secp256k1PublicKey};
use radix_engine_interface::object_modules::metadata::MetadataValue;
use radixd_index_store::{Store, kv_entry_value, node_entry_key, vault_balance_value};
use radixd_ledger_types::test_support::test_node as node;

use super::super::access_controller::tests::controller_records;
use super::super::tests::{
    field_row, linked_records, mainnet_node as id, network_of, node_in, pool_state, row,
};
use super::*;
use crate::support_tests::TableRow;

fn metadata_row(node: &NodeId, key: &str, raw: &[u8]) -> TableRow {
    let mut row_key = node_entry_key(node.as_bytes(), &scrypto_encode(key).unwrap());
    row_key.extend(1u64.to_be_bytes());
    (
        Table::MetadataEntry,
        row_key,
        kv_entry_value(Some(raw), true),
    )
}

fn vault_rows(vault: &NodeId, resource: &NodeId, balance: Decimal) -> [TableRow; 2] {
    let attos = balance.attos().to_le_bytes();
    let key = vault.as_bytes().to_vec();
    [
        (Table::VaultResource, key.clone(), resource.0.to_vec()),
        (Table::VaultBalance, key, vault_balance_value(attos, 1)),
    ]
}

fn validator(unit: NodeId, claim: NodeId, stake: NodeId) -> ValidatorState {
    let other = Own(node(EntityType::InternalFungibleVault, 200));
    ValidatorState {
        sorted_key: None,
        key: Secp256k1PublicKey([2; 33]),
        is_registered: true,
        accepts_delegated_stake: true,
        validator_fee_factor: Decimal::ZERO,
        validator_fee_change_request: None,
        stake_unit_resource: ResourceAddress::new_or_panic(unit.0),
        stake_xrd_vault_id: Own(stake),
        claim_nft: ResourceAddress::new_or_panic(claim.0),
        pending_xrd_withdraw_vault_id: other,
        locked_owner_stake_unit_vault_id: other,
        pending_owner_stake_unit_unlock_vault_id: other,
        pending_owner_stake_unit_withdrawals: BTreeMap::new(),
        already_unlocked_owner_stake_unit_amount: Decimal::ZERO,
    }
}

fn told(rows: &[TableRow], resource: &NodeId) -> Result<Option<Value>, DataError> {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.seed(rows).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    native_resource_details(&store.view(), &enc, resource, 1)
}

/// The resources among 646 entities of mainnet at one version: 90 units of pools of two
/// resources (some with none left), 2 of one, 1 of three, 25 validators' units and claims, XRD
/// and four badges as the Gateway told them, and nothing for the rest, 8 of which say they are
/// a pool's and are not its units.
#[test]
fn mainnet_resources_are_what_the_gateway_tells() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let decimal = |amount: &Value| Decimal::try_from(amount.as_str().unwrap()).unwrap();
    let records = linked_records();
    let mut rows = Vec::new();
    for record in &records {
        if record.get("vault").is_some() {
            let (vault, resource) = (id(&record["vault"]), id(&record["resource"]));
            rows.extend(vault_rows(&vault, &resource, decimal(&record["balance"])));
            continue;
        }
        let address = id(&record["address"]);
        for (key, raw) in record["metadata"].as_object().into_iter().flatten() {
            let raw = hex::decode(raw.as_str().unwrap()).unwrap();
            rows.push(metadata_row(&address, key, &raw));
        }
        if let Some(supply) = record.get("supply") {
            let supply = field_row(&decimal(supply));
            rows.push(row(&address, MAIN_FIELDS_PARTITION, &[1], 1, supply));
        }
        if let Some(state) = record.get("state") {
            let vaults: Vec<_> = state["vaults"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| ((!v[0].is_null()).then(|| id(&v[0])), id(&v[1])))
                .collect();
            let unit = id(&state["unit"]);
            let state = match state["blueprint"].as_str().unwrap() {
                "Validator" => field_row(&validator(unit, id(&state["claim"]), vaults[0].1)),
                pool => field_row(&pool_state(pool, &vaults, unit)),
            };
            rows.push(row(&address, MAIN_FIELDS_PARTITION, &[0], 1, state));
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    store.seed(&rows).unwrap();
    let (mut checked, mut native) = (0, 0);
    for record in &records {
        let Some(address) = record.get("address").map(id) else {
            continue;
        };
        if !address.is_global_resource_manager() {
            continue;
        }
        let ours = native_resource_details(&store.view(), &enc, &address, 1).unwrap();
        let want = record["details"].get("native_resource_details");
        assert_eq!(ours.as_ref(), want, "{}", record["address"]);
        checked += 1;
        native += usize::from(ours.is_some());
    }
    assert_eq!((checked, native), (312, 148));
}

/// The recovery badges of 59 access controllers, with states of both versions, are told as the
/// Gateway tells them; a resource that only says it is one is not.
#[test]
fn an_access_controller_s_badge_is_the_one_its_state_names() {
    let other = node(EntityType::GlobalNonFungibleResourceManager, 3);
    let records = controller_records();
    let mut checked = 0;
    for record in records.iter().filter(|r| r.get("badge").is_some()) {
        let network = network_of(record);
        let id = |address: &Value| node_in(&network, address);
        let controller = id(&record["controller"]);
        let last = records
            .iter()
            .rfind(|r| r.get("address") == Some(&record["controller"]))
            .unwrap();
        let state = hex::decode(last["substate"].as_str().unwrap()).unwrap();
        let says = hex::decode(record["metadata"].as_str().unwrap()).unwrap();
        let badge = id(&record["badge"]);
        let rows = [
            row(&controller, MAIN_FIELDS_PARTITION, &[0], 1, state),
            metadata_row(&badge, "access_controller", &says),
            metadata_row(&other, "access_controller", &says),
        ];
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        store.seed(&rows).unwrap();
        let enc = AddressBech32Encoder::new(&network);
        let told = |badge| native_resource_details(&store.view(), &enc, badge, 1).unwrap();
        assert_eq!(
            told(&badge).as_ref(),
            Some(&record["native_resource_details"])
        );
        assert_eq!(told(&other), None);
        checked += 1;
    }
    assert_eq!(checked, 59);
}

/// A vault the index does not know is an error, not a unit worth nothing.
#[test]
fn a_unit_backed_by_an_unknown_vault_is_not_told() {
    let pool = node(EntityType::GlobalOneResourcePool, 1);
    let unit = node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let says = MetadataValue::GlobalAddress(GlobalAddress::new_or_panic(pool.0));
    let state = field_row(&pool_state("OneResourcePool", &[(None, vault)], unit));
    let mut rows = vec![
        metadata_row(&unit, "pool", &scrypto_encode(&says).unwrap()),
        row(&pool, MAIN_FIELDS_PARTITION, &[0], 1, state),
        row(
            &unit,
            MAIN_FIELDS_PARTITION,
            &[1],
            1,
            field_row(&Decimal::ONE),
        ),
    ];
    assert!(matches!(told(&rows, &unit), Err(DataError::Malformed)));
    rows.extend(vault_rows(&vault, XRD.as_node_id(), Decimal::ONE));
    let value = told(&rows, &unit).unwrap().unwrap();
    assert_eq!(value["unit_redemption_value"][0]["amount"], "1");
}

#[test]
fn a_unit_s_worth_is_cut_and_may_not_fit_a_decimal() {
    let amount = |text: &str| Decimal::try_from(text).unwrap();
    let worth = |a: &str, b: &str| per_unit(amount(a), amount(b));
    assert_eq!(worth("2", "3").unwrap(), "0.666666666666666666");
    assert_eq!(worth("0", "3").unwrap(), "0");
    assert_eq!(worth("1", "0"), None);
    assert_eq!(worth("-1", "1"), None);
    let atto = Decimal::from_attos(I192::ONE);
    let most = per_unit(Decimal::MAX, atto).unwrap();
    assert_eq!(most, Decimal::MAX.attos().to_string());
}

/// A resource's metadata may name any issuer: only what the issuer's own state says counts.
#[test]
fn a_resource_its_issuer_does_not_name_is_not_native() {
    let resource = node(EntityType::GlobalFungibleResourceManager, 2);
    let other = node(EntityType::GlobalFungibleResourceManager, 3);
    let claim = node(EntityType::GlobalNonFungibleResourceManager, 4);
    let vault = node(EntityType::InternalFungibleVault, 5);
    let pool = node(EntityType::GlobalOneResourcePool, 1);
    let of = node(EntityType::GlobalValidator, 1);
    let says = |key: &str, issuer: NodeId| {
        let issuer = MetadataValue::GlobalAddress(GlobalAddress::new_or_panic(issuer.0));
        metadata_row(&resource, key, &scrypto_encode(&issuer).unwrap())
    };
    let state =
        |issuer: &NodeId, state: Vec<u8>| row(issuer, MAIN_FIELDS_PARTITION, &[0], 1, state);
    let of_pool = field_row(&pool_state("OneResourcePool", &[(None, vault)], other));
    for rows in [
        // The index holds no state of the issuer.
        vec![says("pool", pool)],
        vec![says("pool", pool), state(&pool, of_pool)],
        vec![
            says("validator", of),
            state(&of, field_row(&validator(other, claim, vault))),
        ],
    ] {
        assert!(matches!(told(&rows, &resource), Ok(None)));
    }
}
