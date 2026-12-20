//! Builders the workspace's tests share (feature `test-support`, never on in a build).

use super::{
    ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    LedgerTransactionReceipt, SubstateChangeAction,
};
use radix_common::prelude::*;

/// A node id of `kind` whose other bytes are all `n`.
pub fn test_node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

/// A node id of `kind` holding `n` big-endian in bytes 1 to 4, zeros after.
pub fn test_node_be(kind: EntityType, n: u32) -> NodeId {
    let mut bytes = [0u8; NodeId::LENGTH];
    bytes[0] = kind as u8;
    bytes[1..5].copy_from_slice(&n.to_be_bytes());
    NodeId(bytes)
}

/// One substate change: node, partition number, substate key and what happened to it.
pub type TestChange = (NodeId, u8, SubstateKey, SubstateChangeAction);

/// A successful receipt with no changes and no events.
pub fn empty_receipt() -> LedgerTransactionReceipt {
    LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: vec![],
    }
}

/// Adds `change` to `receipt`; a later change to the same substate replaces the earlier one.
pub fn add_change(
    receipt: &mut LedgerTransactionReceipt,
    (node, partition, key, action): TestChange,
) {
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .entry(node)
        .or_insert_with(index_map_new)
        .entry(PartitionNumber(partition))
        .or_insert_with(index_map_new)
        .insert(key, action);
}

/// A successful receipt holding `changes` in order, with no events.
pub fn receipt_with(changes: impl IntoIterator<Item = TestChange>) -> LedgerTransactionReceipt {
    let mut receipt = empty_receipt();
    for change in changes {
        add_change(&mut receipt, change);
    }
    receipt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_keep_the_layouts_tests_expect() {
        let a = test_node(EntityType::GlobalAccount, 7);
        assert_eq!(a.as_bytes()[0], EntityType::GlobalAccount as u8);
        assert!(a.as_bytes()[1..].iter().all(|b| *b == 7));
        let b = test_node_be(EntityType::InternalFungibleVault, 0x0102_0304);
        assert_eq!(
            b.as_bytes()[..5],
            [EntityType::InternalFungibleVault as u8, 1, 2, 3, 4]
        );
        assert!(b.as_bytes()[5..].iter().all(|b| *b == 0));
    }

    #[test]
    fn receipt_with_groups_changes_by_node_and_partition_in_order() {
        let n = test_node(EntityType::GlobalAccount, 1);
        let create = |v: u8| SubstateChangeAction::Create { new: vec![v] };
        let r = receipt_with([
            (n, 64, SubstateKey::Field(0), create(1)),
            (n, 64, SubstateKey::Field(1), create(2)),
            (n, 65, SubstateKey::Field(0), create(3)),
            (n, 64, SubstateKey::Field(0), create(4)),
        ]);
        assert_eq!(r.outcome, LedgerTransactionOutcome::Success);
        assert!(r.application_events.is_empty());
        assert!(
            r.state_changes
                .partition_level_changes
                .by_node_id
                .is_empty()
        );
        let parts = &r.state_changes.substate_level_changes.by_node_id[&n];
        assert_eq!(parts.keys().map(|p| p.0).collect::<Vec<_>>(), [64, 65]);
        let p64 = &parts[&PartitionNumber(64)];
        assert_eq!(p64.len(), 2);
        assert_eq!(p64[&SubstateKey::Field(0)], create(4));
        assert_eq!(receipt_with([]), empty_receipt());
    }
}
