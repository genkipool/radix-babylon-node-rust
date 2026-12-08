//! Who owns each node: the links the signed state changes create, kept from genesis on.
//!
//! Every substate value written names the nodes it owns (`Own` values in its SBOR). Following
//! those links upwards from a vault reaches its global ancestor (the account, component, pool,
//! validator...) the node attributes balance changes to. A vault's resource is the outer object
//! its `TypeInfo` names when it is created.

use std::collections::HashMap;

use radix_common::prelude::*;
use radix_engine_interface::types::TYPE_INFO_FIELD_PARTITION;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

/// A component's royalty fields; a vault owned from there holds royalties.
const ROYALTY_PARTITION: PartitionNumber = PartitionNumber(3);

/// The longest chain of owners followed; deeper means a cycle or corrupt data.
const MAX_DEPTH: usize = 64;

/// Where a node is owned from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parent {
    pub node: NodeId,
    pub partition: PartitionNumber,
}

/// Why a receipt cannot be followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AncestryError {
    /// A substate value that is not SBOR.
    Undecodable(NodeId),
}

/// Owners and vault resources, as built from the receipts seen so far (or seeded).
#[derive(Debug, Default, Clone)]
pub struct Ancestry {
    parents: HashMap<NodeId, Parent>,
    resources: HashMap<NodeId, NodeId>,
}

fn owned_and_referenced(
    value: &ScryptoValue,
    owned: &mut Vec<NodeId>,
    referenced: &mut Vec<NodeId>,
) {
    match value {
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Own(own),
        } => owned.push(own.0),
        ScryptoValue::Custom {
            value: ScryptoCustomValue::Reference(r),
        } => referenced.push(r.0),
        ScryptoValue::Enum { fields, .. } | ScryptoValue::Tuple { fields } => {
            fields
                .iter()
                .for_each(|f| owned_and_referenced(f, owned, referenced));
        }
        ScryptoValue::Array { elements, .. } => {
            elements
                .iter()
                .for_each(|e| owned_and_referenced(e, owned, referenced));
        }
        ScryptoValue::Map { entries, .. } => entries.iter().for_each(|(k, v)| {
            owned_and_referenced(k, owned, referenced);
            owned_and_referenced(v, owned, referenced);
        }),
        _ => {}
    }
}

impl Ancestry {
    /// Learns from one receipt: every node a written value owns gets that substate's node as
    /// its parent, and a fungible vault created here gets its resource.
    ///
    /// # Errors
    /// A written value that is not SBOR.
    pub fn learn_from(&mut self, receipt: &LedgerTransactionReceipt) -> Result<(), AncestryError> {
        for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
            for (partition, keys) in partitions {
                for change in keys.values() {
                    let new = match change {
                        SubstateChangeAction::Create { new }
                        | SubstateChangeAction::Update { new, .. } => new,
                        SubstateChangeAction::Delete { .. } => continue,
                    };
                    let value: ScryptoValue =
                        scrypto_decode(new).map_err(|_| AncestryError::Undecodable(*node))?;
                    let (mut owned, mut referenced) = (Vec::new(), Vec::new());
                    owned_and_referenced(&value, &mut owned, &mut referenced);
                    for child in owned {
                        self.parents.insert(
                            child,
                            Parent {
                                node: *node,
                                partition: *partition,
                            },
                        );
                    }
                    let resource_kind = match node.entity_type() {
                        Some(EntityType::InternalFungibleVault) => {
                            Some(EntityType::GlobalFungibleResourceManager)
                        }
                        Some(EntityType::InternalNonFungibleVault) => {
                            Some(EntityType::GlobalNonFungibleResourceManager)
                        }
                        _ => None,
                    };
                    if *partition == TYPE_INFO_FIELD_PARTITION && resource_kind.is_some() {
                        let resource = referenced
                            .into_iter()
                            .find(|r| r.entity_type() == resource_kind);
                        if let Some(resource) = resource {
                            self.resources.insert(*node, resource);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Records what is known from elsewhere (a state query) about a vault made before the
    /// receipts seen: its global owner, the partition it is owned from, and its resource.
    pub fn seed_vault(&mut self, vault: NodeId, owner: Parent, resource: NodeId) {
        self.parents.entry(vault).or_insert(owner);
        self.resources.entry(vault).or_insert(resource);
    }

    /// The node's direct owner, if known.
    #[must_use]
    pub fn parent(&self, node: &NodeId) -> Option<Parent> {
        self.parents.get(node).copied()
    }

    /// The first global node up the chain of owners (the node itself if global).
    #[must_use]
    pub fn global_root(&self, node: &NodeId) -> Option<NodeId> {
        let mut current = *node;
        for _ in 0..MAX_DEPTH {
            if current.is_global() {
                return Some(current);
            }
            current = self.parents.get(&current)?.node;
        }
        None
    }

    /// The resource a vault holds, if known.
    #[must_use]
    pub fn resource_of(&self, vault: &NodeId) -> Option<NodeId> {
        self.resources.get(vault).copied()
    }

    /// Whether a vault holds royalties: owned from a component's royalty fields, or by a package
    /// (whose only vault is its royalty accumulator).
    #[must_use]
    pub fn is_royalty_vault(&self, vault: &NodeId) -> bool {
        self.parents.get(vault).is_some_and(|p| {
            p.partition == ROYALTY_PARTITION
                || p.node.entity_type() == Some(EntityType::GlobalPackage)
        })
    }
}

#[cfg(test)]
#[path = "ancestry_tests.rs"]
mod tests;
