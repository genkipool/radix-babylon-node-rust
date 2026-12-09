//! The substates `/state/entity/details` reads, kept as written: a global entity's `TypeInfo`,
//! its royalty module (fields and method royalties), its role assignment module (owner role
//! and role rules) and its main fields (a component's state, an account's deposit rule, a
//! resource's divisibility, id type and supply, ...); a package's main partitions up to its
//! code's VM types (fields, blueprint definitions and dependencies, royalties, auth templates
//! and VM types). Each is kept as the node stores it (the field or entry substate's SBOR).
//!
//! Left out: the consensus manager and the transaction tracker (written every round), the
//! collections of other entities (an account's vaults, a resource's non-fungible data...) and
//! packages' code.

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

/// `TypeInfo`'s partition (one field, 0).
pub const TYPE_INFO_PARTITION: u8 = 0;
/// The royalty module's fields (a component's royalty vault and its switch).
pub const ROYALTY_FIELDS_PARTITION: u8 = 3;
/// The royalty module's method royalties (a map keyed by method name).
pub const ROYALTY_CONFIG_PARTITION: u8 = 4;
/// The role assignment module's fields (the owner role).
pub const OWNER_ROLE_PARTITION: u8 = 5;
/// The role assignment module's rules (a map keyed by `ModuleRoleKey`).
pub const ROLE_RULES_PARTITION: u8 = 6;
/// The main module's first partition: its fields.
pub const MAIN_FIELDS_PARTITION: u8 = 64;
/// A package's partition of code VM types, the last kept.
pub const PACKAGE_VM_TYPE_PARTITION: u8 = 69;

/// Whether a substate is one this module keeps.
#[must_use]
pub fn kept(node: &NodeId, partition: u8, key: &SubstateKey) -> bool {
    let Some(kind) = node.entity_type() else {
        return false;
    };
    if !kind.is_global()
        || matches!(
            kind,
            EntityType::GlobalConsensusManager | EntityType::GlobalTransactionTracker
        )
    {
        return false;
    }
    let field = matches!(key, SubstateKey::Field(_));
    let map = matches!(key, SubstateKey::Map(_));
    match partition {
        TYPE_INFO_PARTITION => *key == SubstateKey::Field(0),
        // Partition 64 holds a blueprint's fields, or its first collection when it has none
        // (an account locker's): only fields are kept.
        ROYALTY_FIELDS_PARTITION | OWNER_ROLE_PARTITION | MAIN_FIELDS_PARTITION => field,
        ROYALTY_CONFIG_PARTITION | ROLE_RULES_PARTITION => map,
        p if kind == EntityType::GlobalPackage => {
            map && p <= PACKAGE_VM_TYPE_PARTITION && p > MAIN_FIELDS_PARTITION
        }
        _ => false,
    }
}

/// A substate key as the index keeps it: a field's index (one byte), or a map key's SBOR
/// (prefix-free). Partitions hold one kind of key, so the two never meet.
#[must_use]
pub fn substate_key_bytes(key: &SubstateKey) -> Option<Vec<u8>> {
    match key {
        SubstateKey::Field(n) => Some(vec![*n]),
        SubstateKey::Map(k) => Some(k.clone()),
        SubstateKey::Sorted(_) => None,
    }
}

/// One write to a kept substate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubstateWrite {
    pub node: NodeId,
    pub partition: u8,
    /// See [`substate_key_bytes`].
    pub key: Vec<u8>,
    /// The substate after the write; `None` when deleted.
    pub value: Option<Vec<u8>>,
}

/// What one transaction wrote to kept substates, in the receipt's order.
#[must_use]
pub fn substate_writes(receipt: &LedgerTransactionReceipt) -> Vec<SubstateWrite> {
    let mut out = Vec::new();
    for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        for (partition, entries) in partitions {
            for (key, change) in entries {
                if !kept(node, partition.0, key) {
                    continue;
                }
                let Some(key) = substate_key_bytes(key) else {
                    continue;
                };
                let value = match change {
                    SubstateChangeAction::Create { new }
                    | SubstateChangeAction::Update { new, .. } => Some(new.clone()),
                    SubstateChangeAction::Delete { .. } => None,
                };
                out.push(SubstateWrite {
                    node: *node,
                    partition: partition.0,
                    key,
                    value,
                });
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "substates_tests.rs"]
mod tests;
