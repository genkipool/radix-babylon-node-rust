use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;
use radixd_ledger_types::SubstateChangeAction::{Create, Delete};
use radixd_ledger_types::test_support::add_change;

use super::{VaultMovement, affected_entities, event_emitters, vault_movements};
use crate::tests::{event, node, receipt};
use crate::{Ancestry, ChangeError, Parent};

/// A vault in a store of a component, and the ancestry that says so.
fn owned() -> (NodeId, NodeId, NodeId, Ancestry) {
    let component = node(EntityType::GlobalGenericComponent, 1);
    let store = node(EntityType::InternalKeyValueStore, 2);
    let vault = node(EntityType::InternalNonFungibleVault, 3);
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 4);
    let mut ancestry = Ancestry::default();
    let partition = PartitionNumber(64);
    for (child, node) in [(store, component), (vault, store)] {
        ancestry.restore_parent(child, Parent { node, partition });
    }
    ancestry.restore_resource(vault, resource);
    (component, vault, resource, ancestry)
}

#[test]
fn a_write_or_a_delete_deep_inside_an_entity_affects_the_entity() {
    let (component, vault, resource, ancestry) = owned();
    let key = SubstateKey::Field(0);
    let mut r = receipt(vec![]);
    let gone = Delete { previous: vec![1] };
    add_change(&mut r, (vault, 64, key.clone(), gone));
    add_change(&mut r, (resource, 64, key.clone(), Create { new: vec![1] }));
    // A node listed with no change in it is not affected.
    let quiet = node(EntityType::GlobalAccount, 5);
    let nodes = &mut r.state_changes.substate_level_changes.by_node_id;
    nodes.insert(quiet, index_map_new());
    assert_eq!(
        affected_entities(&r, &ancestry),
        Ok([component, resource].into())
    );
    let stray = node(EntityType::InternalKeyValueStore, 9);
    add_change(&mut r, (stray, 64, key, Create { new: vec![1] }));
    let unknown = Err(ChangeError::UnknownOwner(stray));
    assert_eq!(affected_entities(&r, &ancestry), unknown);
}

#[test]
fn an_event_is_its_emitter_s_owner_s_and_a_function_s_its_package_s() {
    let (component, vault, _, ancestry) = owned();
    let function = Emitter::Function(BlueprintId::new(&FAUCET_PACKAGE, "Faucet"));
    let r = receipt(vec![
        event(Emitter::Method(vault, ModuleId::Main), "Any", vec![]),
        event(function, "Any", vec![]),
    ]);
    let expected = [component, FAUCET_PACKAGE.into_node_id()].into();
    assert_eq!(event_emitters(&r, &ancestry), Ok(expected));
    let stray = node(EntityType::InternalFungibleVault, 9);
    let r = receipt(vec![event(
        Emitter::Method(stray, ModuleId::Main),
        "Any",
        vec![],
    )]);
    let unknown = Err(ChangeError::UnknownOwner(stray));
    assert_eq!(event_emitters(&r, &ancestry), unknown);
}

#[test]
fn only_a_vault_s_own_deposits_and_withdrawals_move() {
    let (component, vault, resource, mut ancestry) = owned();
    let main = |node, name| event(Emitter::Method(node, ModuleId::Main), name, vec![]);
    let movement = |deposit| VaultMovement {
        deposit,
        owner: component,
        resource,
    };
    let r = receipt(vec![
        main(vault, "DepositEvent"),
        main(vault, "DepositEvent"),
        main(vault, "RecallEvent"),
        // The same names from elsewhere: a component's own event, a vault's other module.
        main(component, "WithdrawEvent"),
        event(
            Emitter::Method(vault, ModuleId::Metadata),
            "WithdrawEvent",
            vec![],
        ),
    ]);
    assert_eq!(vault_movements(&r, &ancestry), Ok([movement(true)].into()));
    let r = receipt(vec![main(vault, "WithdrawEvent")]);
    assert_eq!(vault_movements(&r, &ancestry), Ok([movement(false)].into()));
    let bare = node(EntityType::InternalFungibleVault, 9);
    let r = receipt(vec![main(bare, "DepositEvent")]);
    let no_owner = Err(ChangeError::UnknownOwner(bare));
    assert_eq!(vault_movements(&r, &ancestry), no_owner);
    let parent = Parent {
        node: component,
        partition: PartitionNumber(64),
    };
    ancestry.restore_parent(bare, parent);
    let no_resource = Err(ChangeError::UnknownResource(bare));
    assert_eq!(vault_movements(&r, &ancestry), no_resource);
}
