use super::*;
use radixd_index_store::Store;

#[test]
fn an_account_s_details_hold_its_deposit_rule_and_royalty_config() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let account = node(EntityType::GlobalAccount, 4);
    // `AccountSubstate { default_deposit_rule: Reject }`.
    let state = ScryptoValue::Tuple {
        fields: vec![ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![],
        }],
    };
    store
        .seed(&[
            row(
                &account,
                0,
                &[0],
                2,
                type_info_row(ACCOUNT_PACKAGE, "Account"),
            ),
            row(&account, 64, &[0], 2, field_row(&state)),
        ])
        .unwrap();
    let opt_ins = DetailsOptIns {
        royalty_config: true,
        ..DetailsOptIns::default()
    };
    let details = entity_details(&store.view(), &enc, &account, 3, opt_ins)
        .unwrap()
        .unwrap();
    assert_eq!(details["type"], "Component");
    assert_eq!(details["blueprint_name"], "Account");
    assert_eq!(details["blueprint_version"], "1.0.0");
    assert_eq!(
        details["package_address"],
        enc.encode(ACCOUNT_PACKAGE.as_node_id().as_bytes()).unwrap()
    );
    assert_eq!(details["state"], json!({"default_deposit_rule": "Reject"}));
    assert_eq!(details["royalty_config"], json!({"is_enabled": false}));
    // No owner role in the index: no role assignments.
    assert!(details.get("role_assignments").is_none());
    // Before the account existed, no details.
    assert!(
        entity_details(&store.view(), &enc, &account, 1, opt_ins)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_validator_s_sorted_key_is_written_with_its_database_sort_key() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let vault = Own(node(EntityType::InternalFungibleVault, 5));
    let resource =
        ResourceAddress::new_or_panic(node(EntityType::GlobalFungibleResourceManager, 6).0);
    let key =
        hex::decode("5c80837f60af0e907b2075d3e13a71ab68fc72059cb772bce769bc3d8db34577").unwrap();
    let state = ValidatorState {
        sorted_key: Some(([0xd8, 0x24], key)),
        key: Secp256k1PublicKey([2; 33]),
        is_registered: true,
        accepts_delegated_stake: false,
        validator_fee_factor: Decimal::ONE,
        validator_fee_change_request: None,
        stake_unit_resource: resource,
        stake_xrd_vault_id: vault,
        claim_nft: resource,
        pending_xrd_withdraw_vault_id: vault,
        locked_owner_stake_unit_vault_id: vault,
        pending_owner_stake_unit_unlock_vault_id: vault,
        pending_owner_stake_unit_withdrawals: BTreeMap::from([(Epoch::of(7), Decimal::from(3))]),
        already_unlocked_owner_stake_unit_amount: Decimal::ZERO,
    };
    let json = validator_json(&enc, &state).unwrap();
    // As the Gateway recorded it for this key.
    assert_eq!(
        json["sorted_key"]["db_sort_key_hex"],
        "d824b03c9041ec55fe93c2eb5a9b142eddb955d1849b5c80837f60af0e907b2075d3e13a71ab68fc72059cb772bce769bc3d8db34577"
    );
    assert_eq!(json["sorted_key"]["sort_prefix_hex"], "d824");
    assert_eq!(json["validator_fee_factor"], "1");
    assert_eq!(json["validator_fee_change_request"], Value::Null);
    let changing = ValidatorState {
        validator_fee_change_request: Some(FeeChange {
            epoch_effective: Epoch::of(9),
            new_fee_factor: Decimal::from(2),
        }),
        ..state.clone()
    };
    assert_eq!(
        validator_json(&enc, &changing).unwrap()["validator_fee_change_request"],
        json!({"epoch_effective": 9, "new_fee_factor": "2"})
    );
    assert_eq!(
        json["pending_owner_stake_unit_withdrawals"],
        json!([{"epoch_unlocked": 7, "stake_unit_amount": "3"}])
    );
    assert_eq!(
        json["stake_xrd_vault"]["entity_type"],
        "InternalFungibleVault"
    );
    assert_eq!(json["stake_xrd_vault"]["is_global"], false);
}

#[test]
fn a_royalty_vault_is_found_where_its_entity_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let component = node(EntityType::GlobalGenericComponent, 1);
    let package = node(EntityType::GlobalPackage, 2);
    let (v1, v2) = (
        node(EntityType::InternalFungibleVault, 3),
        node(EntityType::InternalFungibleVault, 4),
    );
    store
        .seed(&[
            row(&component, 3, &[0], 2, field_row(&(Own(v1),))),
            row(&package, 64, &[0], 2, field_row(&(Own(v2),))),
        ])
        .unwrap();
    assert_eq!(
        royalty_vault(&store.view(), &component, 5).unwrap(),
        Some(v1)
    );
    assert_eq!(royalty_vault(&store.view(), &package, 5).unwrap(), Some(v2));
    assert_eq!(royalty_vault(&store.view(), &component, 1).unwrap(), None);
}

/// A component with a royalty module shows its royalty vault's balance when asked; a royalty
/// rule that is not a royalty amount is left out rather than guessed at.
#[test]
fn a_component_s_royalty_vault_balance_is_shown_and_an_unreadable_rule_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let package = PackageAddress::new_or_panic(node(EntityType::GlobalPackage, 9).0);
    let component = node(EntityType::GlobalGenericComponent, 1);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let royalty = [AttachedModuleId::Royalty];
    store
        .seed(&[
            row(
                &component,
                0,
                &[0],
                1,
                type_info_row_with(package, "Bp", &royalty),
            ),
            row(
                &component,
                ROYALTY_FIELDS,
                &[0],
                1,
                field_row(&(Own(vault),)),
            ),
            row(
                &component,
                ROYALTY_CONFIG,
                &scrypto_encode("m").unwrap(),
                1,
                entry_row(&"not an amount"),
            ),
            (
                Table::VaultHistory,
                radixd_index_store::versioned_key(vault.as_bytes(), 1),
                Decimal::from(5).attos().to_le_bytes().to_vec(),
            ),
        ])
        .unwrap();
    let opt_ins = DetailsOptIns {
        royalty_vault_balance: true,
        royalty_config: true,
        ..DetailsOptIns::default()
    };
    let details = entity_details(&store.view(), &enc, &component, 2, opt_ins)
        .unwrap()
        .unwrap();
    assert_eq!(details["royalty_vault_balance"], "5");
    assert_eq!(details["royalty_config"], json!({"is_enabled": false}));
    // Not asked for: no balance.
    let details = entity_details(&store.view(), &enc, &component, 2, DetailsOptIns::default())
        .unwrap()
        .unwrap();
    assert!(details.get("royalty_vault_balance").is_none());
    // A vault deleted by then has no balance: left out, not an error.
    store
        .seed(&[(
            Table::VaultHistory,
            radixd_index_store::versioned_key(vault.as_bytes(), 3),
            Vec::new(),
        )])
        .unwrap();
    let details = entity_details(&store.view(), &enc, &component, 3, opt_ins)
        .unwrap()
        .unwrap();
    assert!(details.get("royalty_vault_balance").is_none());
}

/// A substate that is not a versioned field gives no payload.
#[test]
fn a_field_payload_is_read_only_from_a_versioned_tuple() {
    use crate::substates::field_payload;
    let encode = |v: ScryptoValue| scrypto_encode(&v).unwrap();
    assert!(field_payload(&encode(ScryptoValue::U8 { value: 7 })).is_none());
    let not_a_tuple = ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::U8 { value: 7 }],
    };
    assert!(field_payload(&encode(not_a_tuple)).is_none());
    assert!(field_payload(&field_row(&7u8)).is_some());
}

#[test]
fn a_pool_s_state_is_the_gateway_s() {
    // Real pools of each kind, their state built from the vaults and resources the Gateway
    // gave for them, read back as the Gateway's JSON.
    let recorded: Value =
        serde_json::from_str(&radixd_testdata::text("gateway-mainnet/pool-states.json").unwrap())
            .unwrap();
    let network = NetworkDefinition::mainnet();
    let enc = AddressBech32Encoder::new(&network);
    let dec = radix_common::address::AddressBech32Decoder::new(&network);
    let id = |address: &Value| {
        let (_, bytes) = dec.validate_and_decode(address.as_str().unwrap()).unwrap();
        NodeId(bytes.try_into().unwrap())
    };
    let reference = |address: &Value| ScryptoValue::Custom {
        value: ScryptoCustomValue::Reference(Reference(id(address))),
    };
    // `Vault(Own)` and `ResourceManager(ResourceAddress)`: newtypes, one-field tuples.
    let vault = |reference: &Value| ScryptoValue::Tuple {
        fields: vec![ScryptoValue::Custom {
            value: ScryptoCustomValue::Own(Own(id(&reference["entity_address"]))),
        }],
    };
    let manager = |address: &Value| ScryptoValue::Tuple {
        fields: vec![reference(address)],
    };
    let items = recorded["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    for item in items {
        let name = item["blueprint_name"].as_str().unwrap();
        let state = &item["state"];
        let vaults = match name {
            "OneResourcePool" => vault(&state["vault"]),
            "TwoResourcePool" => ScryptoValue::Array {
                element_value_kind: ValueKind::Tuple,
                elements: state["vaults"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| ScryptoValue::Tuple {
                        fields: vec![reference(&v["resource_address"]), vault(&v["vault"])],
                    })
                    .collect(),
            },
            _ => ScryptoValue::Map {
                key_value_kind: ValueKind::Custom(ScryptoCustomValueKind::Reference),
                value_value_kind: ValueKind::Tuple,
                entries: state["vaults"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| (reference(&v["resource_address"]), vault(&v["vault"])))
                    .collect(),
            },
        };
        let substate = ScryptoValue::Tuple {
            fields: vec![vaults, manager(&state["pool_unit_resource_address"])],
        };
        let ours = native_state(&enc, POOL_PACKAGE, name, &field_row(&substate)).unwrap();
        assert_eq!(ours.as_ref(), Some(state), "{name}");
        // A state of another shape is refused, not guessed at.
        let wrong = ScryptoValue::Tuple {
            fields: vec![manager(&state["pool_unit_resource_address"])],
        };
        assert!(matches!(
            native_state(&enc, POOL_PACKAGE, name, &field_row(&wrong)),
            Err(DataError::Malformed)
        ));
    }
}

/// A royalty amount as the Gateway writes it (`null`: free).
fn royalty_amount(amount: &Value) -> RoyaltyAmount {
    let decimal = || Decimal::try_from(amount["amount"].as_str().unwrap()).unwrap();
    match amount["unit"].as_str() {
        None => RoyaltyAmount::Free,
        Some("XRD") => RoyaltyAmount::Xrd(decimal()),
        _ => RoyaltyAmount::Usd(decimal()),
    }
}

/// The method royalties of 12 components as the mainnet and Stokenet Gateways listed them
/// (`component-royalty-configs.jsonl.zst`, recorded on 5 December 2026), stored as the node
/// keeps them, come out the same, in the same order (free methods included). Most rules were
/// written once, by one transaction; for the one component whose rules were rewritten later,
/// the record holds every write its receipts made (from the Gateway's stream): the latest
/// written lead.
#[test]
fn kept_component_royalty_configs_come_out_the_same() {
    let kept = radixd_testdata::read(
        radixd_testdata::mainnet_dir()
            .join("../gateway-mainnet/component-royalty-configs.jsonl.zst"),
    )
    .unwrap();
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let package = PackageAddress::new_or_panic(node(EntityType::GlobalPackage, 9).0);
    let opt_ins = DetailsOptIns {
        royalty_config: true,
        ..DetailsOptIns::default()
    };
    let (mut checked, mut rewritten) = (0, 0);
    for (n, line) in String::from_utf8(kept).unwrap().lines().enumerate() {
        let record: Value = serde_json::from_str(line).unwrap();
        let want = &record["royalty_config"];
        let component = node(EntityType::GlobalGenericComponent, u8::try_from(n).unwrap());
        let writes: Vec<(u64, &Value)> = match record["writes"].as_array() {
            Some(writes) => {
                rewritten += 1;
                writes
                    .iter()
                    .map(|w| (w["state_version"].as_u64().unwrap(), w))
                    .collect()
            }
            None => want["method_rules"]
                .as_array()
                .unwrap()
                .iter()
                .map(|rule| (2, rule))
                .collect(),
        };
        let mut rows = vec![row(&component, 0, &[0], 1, type_info_row(package, "Bp"))];
        for (version, write) in writes {
            let method = write["method_name"].as_str().unwrap();
            rows.push(row(
                &component,
                ROYALTY_CONFIG,
                &scrypto_encode(method).unwrap(),
                version,
                entry_row(&royalty_amount(&write["royalty_amount"])),
            ));
        }
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        store.seed(&rows).unwrap();
        let details = entity_details(&store.view(), &enc, &component, u64::MAX, opt_ins)
            .unwrap()
            .unwrap();
        assert_eq!(&details["royalty_config"], want, "record {n}");
        checked += 1;
    }
    assert_eq!((checked, rewritten), (12, 1));
}
