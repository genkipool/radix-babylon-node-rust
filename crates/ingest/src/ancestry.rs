//! Who owns each node: the links the signed state changes create, kept from genesis on.
//!
//! Every substate value written names the nodes it owns (`Own` values in its SBOR). Following
//! those links upwards from a vault reaches its global ancestor (the account, component, pool,
//! validator...) the node attributes balance changes to. A vault's resource is the outer object
//! its `TypeInfo` names when it is created.

use std::cell::RefCell;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;

use radix_common::prelude::*;
use radix_engine_interface::types::TYPE_INFO_FIELD_PARTITION;
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::partition::written;

/// A component's royalty fields; a vault owned from there holds royalties.
const ROYALTY_PARTITION: PartitionNumber = PartitionNumber(3);

/// The longest chain of owners followed; deeper means a cycle or corrupt data.
const MAX_DEPTH: usize = 64;

/// Where a node is owned from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parent {
    /// The node that owns it.
    pub node: NodeId,
    /// The partition of that node whose substate holds it.
    pub partition: PartitionNumber,
}

impl Parent {
    /// Whether a vault owned from here holds royalties: a component's royalty fields, or a
    /// package (whose only vault is its royalty accumulator).
    #[must_use]
    pub fn keeps_royalties(&self) -> bool {
        self.partition == ROYALTY_PARTITION
            || self.node.entity_type() == Some(EntityType::GlobalPackage)
    }
}

/// Where following a node's owners upwards ends (see [`climb`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Climb {
    /// The first global node up the chain (the node itself if global).
    Root(NodeId),
    /// A node on the way has no known owner.
    Unknown,
    /// More owners than any real chain has: a cycle or corrupt data.
    TooDeep,
}

/// Follows a node's owners upwards to the first global one; `parent_of` gives each node's
/// direct owner.
///
/// # Errors
/// `parent_of`'s.
pub fn climb<E>(
    node: &NodeId,
    mut parent_of: impl FnMut(&NodeId) -> Result<Option<Parent>, E>,
) -> Result<Climb, E> {
    let mut current = *node;
    for _ in 0..MAX_DEPTH {
        if current.is_global() {
            return Ok(Climb::Root(current));
        }
        let Some(parent) = parent_of(&current)? else {
            return Ok(Climb::Unknown);
        };
        current = parent.node;
    }
    Ok(Climb::TooDeep)
}

/// The owner of a node whose direct one is `parent`, passing over the key-value stores between
/// them: the Gateway's `owner_ancestor_id`. `None` when a store on the way has no known owner.
///
/// # Errors
/// `parent_of`'s.
pub fn owner_above<E>(
    parent: Parent,
    mut parent_of: impl FnMut(&NodeId) -> Result<Option<Parent>, E>,
) -> Result<Option<NodeId>, E> {
    let mut owner = parent.node;
    for _ in 0..MAX_DEPTH {
        if owner.entity_type() != Some(EntityType::InternalKeyValueStore) {
            return Ok(Some(owner));
        }
        let Some(above) = parent_of(&owner)? else {
            return Ok(None);
        };
        owner = above.node;
    }
    Ok(None)
}

/// Why a receipt cannot be followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AncestryError {
    /// A substate value that is not SBOR.
    Undecodable(NodeId),
}

/// What one receipt taught: new owner links and vault resources, to persist.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Learned {
    /// Each node seen owned for the first time, and where from.
    pub parents: Vec<(NodeId, Parent)>,
    /// Each new vault and the resource it holds.
    pub resources: Vec<(NodeId, NodeId)>,
}

/// Owners and vault resources, as built from the receipts seen so far (or seeded).
#[derive(Debug, Default, Clone)]
pub struct Ancestry {
    parents: Links<Parent>,
    resources: Links<NodeId>,
    backing: Option<Arc<dyn AncestryLookup>>,
}

/// Where links not in memory are read from: the indexer's own tables.
pub trait AncestryLookup: std::fmt::Debug + Send + Sync {
    /// Where `node` is owned from; `None` when no row says.
    fn stored_parent(&self, node: &NodeId) -> Option<Parent>;
    /// The resource `vault` holds; `None` when no row says.
    fn stored_resource(&self, vault: &NodeId) -> Option<NodeId>;
}

/// Links of one kind: the ones learned since the last commit (kept until it), and a bounded
/// cache of older ones read back or committed.
#[derive(Debug, Clone)]
struct Links<V> {
    pending: HashMap<NodeId, V>,
    cache: RefCell<HashMap<NodeId, V>>,
    cap: usize,
}

impl<V> Default for Links<V> {
    fn default() -> Self {
        Self {
            pending: HashMap::new(),
            cache: RefCell::new(HashMap::new()),
            cap: usize::MAX,
        }
    }
}

impl<V: Copy> Links<V> {
    fn held_or_read(&self, key: &NodeId, fetch: impl FnOnce() -> Option<V>) -> Option<V> {
        if let Some(v) = self.pending.get(key) {
            return Some(*v);
        }
        if let Some(v) = self.cache.borrow().get(key) {
            return Some(*v);
        }
        let v = fetch()?;
        self.remember(*key, v);
        Some(v)
    }

    /// Into the cache; a full cache is emptied first (cheap, and every entry can be read back).
    fn remember(&self, key: NodeId, value: V) {
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= self.cap {
            cache.clear();
        }
        cache.insert(key, value);
    }

    fn settle(&mut self) {
        for (k, v) in std::mem::take(&mut self.pending) {
            self.remember(k, v);
        }
    }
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

/// The resource manager kind a vault's `TypeInfo` names (`None`: not a vault).
fn resource_kind(vault: &NodeId) -> Option<EntityType> {
    match vault.entity_type() {
        Some(EntityType::InternalFungibleVault) => Some(EntityType::GlobalFungibleResourceManager),
        Some(EntityType::InternalNonFungibleVault) => {
            Some(EntityType::GlobalNonFungibleResourceManager)
        }
        _ => None,
    }
}

fn resource_among(vault: &NodeId, referenced: Vec<NodeId>) -> Option<NodeId> {
    let kind = resource_kind(vault)?;
    referenced
        .into_iter()
        .find(|r| r.entity_type() == Some(kind))
}

/// The resource of a vault, read from its `TypeInfo` field as stored (`None`: `vault` is not a
/// vault, or the field names no resource of the vault's kind).
///
/// # Errors
/// Bytes that are not SBOR.
pub fn vault_resource(vault: &NodeId, type_info: &[u8]) -> Result<Option<NodeId>, AncestryError> {
    if resource_kind(vault).is_none() {
        return Ok(None);
    }
    let value: ScryptoValue =
        scrypto_decode(type_info).map_err(|_| AncestryError::Undecodable(*vault))?;
    let (mut owned, mut referenced) = (Vec::new(), Vec::new());
    owned_and_referenced(&value, &mut owned, &mut referenced);
    Ok(resource_among(vault, referenced))
}

impl Ancestry {
    /// Learns from one receipt: every node a written value owns gets that substate's node as
    /// its parent, and a fungible vault created here gets its resource.
    ///
    /// # Errors
    /// A written value that is not SBOR.
    pub fn learn_from(
        &mut self,
        receipt: &LedgerTransactionReceipt,
    ) -> Result<Learned, AncestryError> {
        let mut learned = Learned::default();
        for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
            for (partition, keys) in partitions {
                for change in keys.values() {
                    let Some(new) = written(change) else { continue };
                    let value: ScryptoValue =
                        scrypto_decode(new).map_err(|_| AncestryError::Undecodable(*node))?;
                    let (mut owned, mut referenced) = (Vec::new(), Vec::new());
                    owned_and_referenced(&value, &mut owned, &mut referenced);
                    for child in owned {
                        let parent = Parent {
                            node: *node,
                            partition: *partition,
                        };
                        if self.parent(&child) != Some(parent) {
                            self.parents.pending.insert(child, parent);
                            learned.parents.push((child, parent));
                        }
                    }
                    if *partition == TYPE_INFO_FIELD_PARTITION
                        && let Some(resource) = resource_among(node, referenced)
                        && self.resource_of(node) != Some(resource)
                    {
                        self.resources.pending.insert(*node, resource);
                        learned.resources.push((*node, resource));
                    }
                }
            }
        }
        Ok(learned)
    }

    /// Records what is known from elsewhere (a state query) about a vault made before the
    /// receipts seen: its global owner, the partition it is owned from, and its resource. Tests
    /// only (feature `test-support`): the indexer learns vaults from receipts and the seed.
    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_vault(&mut self, vault: NodeId, owner: Parent, resource: NodeId) {
        if self.parent(&vault).is_none() {
            self.parents.remember(vault, owner);
        }
        if self.resource_of(&vault).is_none() {
            self.resources.remember(vault, resource);
        }
    }

    /// An ancestry that reads what it does not hold from the indexer's tables, keeping at most
    /// `cap` older links of each kind in memory (links learned since the last commit are always
    /// kept, so nothing unwritten is ever lost).
    #[must_use]
    pub fn backed_by(lookup: Arc<dyn AncestryLookup>, cap: usize) -> Self {
        let mut a = Self::default();
        a.parents.cap = cap;
        a.resources.cap = cap;
        a.backing = Some(lookup);
        a
    }

    /// The links learned since the last commit are now in the tables: they may leave memory.
    pub fn committed(&mut self) {
        self.parents.settle();
        self.resources.settle();
    }

    /// The links learned since the last commit were not written (a failed stretch): forget them.
    pub fn discard(&mut self) {
        self.parents.pending.clear();
        self.resources.pending.clear();
    }

    /// Links held in memory: (learned and not yet committed, cached).
    #[must_use]
    pub fn held(&self) -> (usize, usize) {
        let pending = self
            .parents
            .pending
            .len()
            .saturating_add(self.resources.pending.len());
        (
            pending,
            self.parents
                .cache
                .borrow()
                .len()
                .saturating_add(self.resources.cache.borrow().len()),
        )
    }

    /// Puts back a link read from the indexer's own tables (on restart).
    pub fn restore_parent(&mut self, child: NodeId, parent: Parent) {
        self.parents.remember(child, parent);
    }

    /// Puts back a vault's resource read from the indexer's own tables (on restart).
    pub fn restore_resource(&mut self, vault: NodeId, resource: NodeId) {
        self.resources.remember(vault, resource);
    }

    /// The node's direct owner, if known.
    #[must_use]
    pub fn parent(&self, node: &NodeId) -> Option<Parent> {
        self.parents
            .held_or_read(node, || self.backing.as_ref()?.stored_parent(node))
    }

    /// The first global node up the chain of owners (the node itself if global).
    #[must_use]
    pub fn global_root(&self, node: &NodeId) -> Option<NodeId> {
        match climb(node, |n| Ok::<_, Infallible>(self.parent(n))) {
            Ok(Climb::Root(root)) => Some(root),
            Ok(Climb::Unknown | Climb::TooDeep) => None,
        }
    }

    /// The node that owns `node` (see [`owner_above`]).
    #[must_use]
    pub fn owner(&self, node: &NodeId) -> Option<NodeId> {
        match owner_above(self.parent(node)?, |n| Ok::<_, Infallible>(self.parent(n))) {
            Ok(owner) => owner,
        }
    }

    /// The resource a vault holds, if known.
    #[must_use]
    pub fn resource_of(&self, vault: &NodeId) -> Option<NodeId> {
        self.resources
            .held_or_read(vault, || self.backing.as_ref()?.stored_resource(vault))
    }

    /// Whether a vault holds royalties (see [`Parent::keeps_royalties`]).
    #[must_use]
    pub fn is_royalty_vault(&self, vault: &NodeId) -> bool {
        self.parent(vault).is_some_and(|p| p.keeps_royalties())
    }
}

#[cfg(test)]
#[path = "ancestry_tests.rs"]
mod tests;
