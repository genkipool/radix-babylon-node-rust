use radix_common::math::U256;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;

use super::*;
use crate::tests::{dec, event, node, receipt, xrd_burn};

fn fungible() -> NodeId {
    node(EntityType::GlobalFungibleResourceManager, 1)
}

fn non_fungible() -> NodeId {
    node(EntityType::GlobalNonFungibleResourceManager, 2)
}

fn amount_event(resource: NodeId, name: &str, amount: &str) -> ApplicationEvent {
    let data = scrypto_encode(&AmountEvent {
        amount: dec(amount),
    })
    .unwrap();
    event(Emitter::Method(resource, ModuleId::Main), name, data)
}

fn ids_event(resource: NodeId, name: &str, ids: &[u64]) -> ApplicationEvent {
    let ids: IndexSet<NonFungibleLocalId> = ids
        .iter()
        .map(|n| NonFungibleLocalId::integer(*n))
        .collect();
    let data = scrypto_encode(&IdsEvent { ids }).unwrap();
    event(Emitter::Method(resource, ModuleId::Main), name, data)
}

fn attos(tokens: &str) -> U256 {
    U256::try_from(dec(tokens).attos()).unwrap()
}

fn supply(minted: &str, burned: &str) -> Supply {
    Supply {
        minted: attos(minted),
        burned: attos(burned),
    }
}

#[test]
fn a_fungible_resource_adds_its_mints_and_burns() {
    let r = receipt(vec![
        amount_event(fungible(), MINT_FUNGIBLE, "10.5"),
        amount_event(fungible(), BURN_FUNGIBLE, "0.25"),
        amount_event(fungible(), MINT_FUNGIBLE, "1"),
    ]);
    let changes = supply_changes(&r).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[&fungible()], supply("11.5", "0.25"));
    assert_eq!(changes[&fungible()].total(), Some(attos("11.25")));
}

#[test]
fn a_non_fungible_id_counts_as_one_whole_token() {
    let r = receipt(vec![
        ids_event(non_fungible(), MINT_NON_FUNGIBLE, &[1, 2, 3]),
        ids_event(non_fungible(), BURN_NON_FUNGIBLE, &[2]),
        ids_event(non_fungible(), MINT_NON_FUNGIBLE, &[]),
    ]);
    let changes = supply_changes(&r).unwrap();
    assert_eq!(changes[&non_fungible()], supply("3", "1"));
}

#[test]
fn resources_come_in_the_order_of_their_first_event() {
    let r = receipt(vec![
        ids_event(non_fungible(), MINT_NON_FUNGIBLE, &[7]),
        xrd_burn("0.5"),
        amount_event(fungible(), MINT_FUNGIBLE, "2"),
        ids_event(non_fungible(), BURN_NON_FUNGIBLE, &[7]),
    ]);
    let changes = supply_changes(&r).unwrap();
    let order: Vec<NodeId> = changes.keys().copied().collect();
    assert_eq!(order, vec![non_fungible(), XRD.into_node_id(), fungible()]);
    assert_eq!(changes[&XRD.into_node_id()], supply("0", "0.5"));
    assert_eq!(changes[&non_fungible()], supply("1", "1"));
}

#[test]
fn only_a_resource_managers_own_main_module_events_count() {
    let vault = node(EntityType::InternalFungibleVault, 9);
    let component = node(EntityType::GlobalGenericComponent, 4);
    let data = scrypto_encode(&AmountEvent { amount: dec("5") }).unwrap();
    let r = receipt(vec![
        // A component emitting an event of the same name.
        event(
            Emitter::Method(component, ModuleId::Main),
            MINT_FUNGIBLE,
            data.clone(),
        ),
        // A resource's metadata module.
        event(
            Emitter::Method(fungible(), ModuleId::Metadata),
            MINT_FUNGIBLE,
            data.clone(),
        ),
        // A function of the blueprint.
        event(
            Emitter::Function(BlueprintId::new(
                &RESOURCE_PACKAGE,
                "FungibleResourceManager",
            )),
            MINT_FUNGIBLE,
            data.clone(),
        ),
        // A vault's events.
        event(
            Emitter::Method(vault, ModuleId::Main),
            "DepositEvent",
            data.clone(),
        ),
        // A fungible event from a non-fungible resource, and the other way round.
        event(
            Emitter::Method(non_fungible(), ModuleId::Main),
            MINT_FUNGIBLE,
            data,
        ),
        ids_event(fungible(), MINT_NON_FUNGIBLE, &[1]),
        // Another event of the resource.
        amount_event(fungible(), "VaultCreationEvent", "1"),
    ]);
    assert!(supply_changes(&r).unwrap().is_empty());
}

#[test]
fn an_undecodable_or_negative_amount_is_refused() {
    let bad = event(
        Emitter::Method(fungible(), ModuleId::Main),
        BURN_FUNGIBLE,
        vec![0x5c, 0x21, 0x00],
    );
    assert_eq!(
        supply_changes(&receipt(vec![bad])),
        Err(SupplyError::Undecodable(fungible()))
    );
    let bad_ids = event(
        Emitter::Method(non_fungible(), ModuleId::Main),
        MINT_NON_FUNGIBLE,
        scrypto_encode(&AmountEvent { amount: dec("1") }).unwrap(),
    );
    assert_eq!(
        supply_changes(&receipt(vec![bad_ids])),
        Err(SupplyError::Undecodable(non_fungible()))
    );
    let negative = amount_event(fungible(), MINT_FUNGIBLE, "-1");
    assert_eq!(
        supply_changes(&receipt(vec![negative])),
        Err(SupplyError::Negative(fungible()))
    );
}

#[test]
fn totals_that_do_not_fit_are_refused() {
    let max = Supply {
        minted: U256::MAX,
        burned: U256::ZERO,
    };
    let one = Supply {
        minted: U256::ONE,
        burned: U256::ZERO,
    };
    assert_eq!(max.checked_add(one), Err(SupplyError::Overflow));
    let burned = Supply {
        minted: U256::ZERO,
        burned: U256::MAX,
    };
    let one_burn = Supply {
        minted: U256::ZERO,
        burned: U256::ONE,
    };
    assert_eq!(burned.checked_add(one_burn), Err(SupplyError::Overflow));
    assert_eq!(one_burn.total(), None);
    assert_eq!(max.checked_add(Supply::default()), Ok(max));
}

#[test]
fn a_row_value_reads_back() {
    let s = Supply {
        minted: U256::MAX - U256::from(7u64),
        burned: attos("3.000000000000000001"),
    };
    let bytes = s.to_bytes();
    assert_eq!(Supply::from_bytes(&bytes), Some(s));
    assert_eq!(Supply::from_bytes(&bytes[..63]), None);
    assert_eq!(Supply::from_bytes(&[bytes.as_slice(), &[0]].concat()), None);
    assert_eq!(Supply::from_bytes(&[0u8; 64]), Some(Supply::default()));
}

#[test]
fn token_strings_print_as_the_gateway_does() {
    assert_eq!(token_string(U256::ZERO), "0");
    assert_eq!(token_string(attos("1")), "1");
    assert_eq!(token_string(attos("24000000000")), "24000000000");
    assert_eq!(token_string(attos("0.5")), "0.5");
    assert_eq!(
        token_string(attos("12.000000000000000001")),
        "12.000000000000000001"
    );
    assert_eq!(token_string(attos("0.10203")), "0.10203");
    // Past what a `Decimal` holds.
    let big = U256::MAX;
    let text = token_string(big);
    let (whole, fraction) = text.split_once('.').unwrap();
    assert!(!fraction.ends_with('0'));
    assert_eq!(format!("{whole}{fraction:0<18}"), big.to_string());
}
