#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::network::NetworkDefinition;
use radix_common::prelude::{EntityType, ScryptoValue, ValueKind};
use radixd_ledger_types::test_support::test_node as node;

use super::super::tests::{field_row, pool_state};
use super::*;

/// A pool's vaults must be pairs of a resource and a vault, each with an address.
#[test]
fn a_pool_whose_vaults_do_not_read_is_an_error() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let unit = node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let told = |name: &str, state: &ScryptoValue| {
        native_state(&enc, POOL_PACKAGE, name, &field_row(state)).is_err()
    };
    let byte = || ScryptoValue::U8 { value: 1 };
    let (two, many) = ("TwoResourcePool", "MultiResourcePool");
    let with_vaults = |name: &str, vaults: ScryptoValue| {
        let ScryptoValue::Tuple { mut fields } = pool_state(name, &[], unit) else {
            panic!()
        };
        fields[0] = vaults;
        ScryptoValue::Tuple { fields }
    };
    let bytes = ScryptoValue::Array {
        element_value_kind: ValueKind::U8,
        elements: vec![byte()],
    };
    assert!(told(two, &with_vaults(two, bytes)));
    let map = ScryptoValue::Map {
        key_value_kind: ValueKind::U8,
        value_value_kind: ValueKind::U8,
        entries: vec![(byte(), byte())],
    };
    assert!(told(many, &with_vaults(many, map)));
    let sound = [(Some(unit), vault)];
    let nowhere = [(Some(NodeId([0; NodeId::LENGTH])), vault)];
    for name in [two, many] {
        assert!(!told(name, &pool_state(name, &sound, unit)), "{name}");
        assert!(told(name, &pool_state(name, &nowhere, unit)), "{name}");
    }
}
