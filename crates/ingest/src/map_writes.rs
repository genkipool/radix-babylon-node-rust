//! Writes to keyed map collections: key-value stores, metadata, and accounts' resource
//! preferences and authorized depositors. Each is a partition of map-keyed entry substates; they
//! differ only in which nodes own them, their partitions, how an entry decodes, how a whole
//! substate's deletion counts and whether the entries holding a value are counted.

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::ChangeError;
use crate::nf_schema::NotAnEntry;

/// One write to a map collection's entry, from a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapWrite {
    /// The node that owns the collection: the store, the entity or the account.
    pub node: NodeId,
    /// The collection's partition.
    pub partition: u8,
    /// The entry's key as stored (its SBOR, with the prefix).
    pub key: Vec<u8>,
    /// The value after the write, as the collection's decoder gives it; `None` when the entry
    /// was removed or emptied.
    pub value: Option<Vec<u8>>,
    /// The entry is locked: its value can no longer change.
    pub locked: bool,
    /// The entry's substate was created by this write (a key seen for the first time, unless
    /// it was removed before).
    pub created: bool,
    /// The change in the node's count of entries holding a value: -1, 0 or 1 (always 0 for a
    /// collection that is not counted).
    pub delta: i8,
}

/// How a collection treats the deletion of a whole entry substate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deletes {
    /// A write of no value (key-value stores).
    Record,
    /// Not a write at all: the Gateway leaves it out (metadata, accounts' rules).
    Skip,
}

/// An entry substate's decoder: its value (`None` when empty) and whether it is locked.
pub(crate) type EntryDecoder = fn(&[u8]) -> Result<(Option<Vec<u8>>, bool), NotAnEntry>;

/// What tells one map collection's writes apart in a receipt.
pub(crate) struct MapSource {
    /// Whether a node owns this collection.
    pub owner: fn(&NodeId) -> bool,
    /// Its partitions, in the order their writes are listed.
    pub partitions: &'static [u8],
    /// How its entry substates decode.
    pub entry: EntryDecoder,
    pub deletes: Deletes,
    /// Whether the entries holding a value are counted (else the previous value is not read).
    pub counted: bool,
}

/// What one transaction wrote to a map collection, in the receipt's order: node by node, then
/// partition by partition.
///
/// # Errors
/// An entry whose key is not a map key, or whose value (or, in a counted collection, previous
/// value) is not an entry.
pub(crate) fn map_writes(
    receipt: &LedgerTransactionReceipt,
    of: &MapSource,
) -> Result<Vec<MapWrite>, ChangeError> {
    let mut out = Vec::new();
    for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if !(of.owner)(node) {
            continue;
        }
        for &partition in of.partitions {
            let Some(entries) = partitions.get(&PartitionNumber(partition)) else {
                continue;
            };
            let bad = || ChangeError::UndecodableId(*node);
            let held = |bytes: &[u8]| {
                if !of.counted {
                    return Ok(false);
                }
                (of.entry)(bytes)
                    .map(|(p, _)| p.is_some())
                    .map_err(|_| bad())
            };
            for (key, change) in entries {
                let SubstateKey::Map(key) = key else {
                    return Err(bad());
                };
                let (value, locked, created, before) = match change {
                    SubstateChangeAction::Create { new } => {
                        let (value, locked) = (of.entry)(new).map_err(|_| bad())?;
                        (value, locked, true, false)
                    }
                    SubstateChangeAction::Update { new, previous } => {
                        let (value, locked) = (of.entry)(new).map_err(|_| bad())?;
                        (value, locked, false, held(previous)?)
                    }
                    SubstateChangeAction::Delete { previous } => match of.deletes {
                        Deletes::Record => (None, false, false, held(previous)?),
                        Deletes::Skip => continue,
                    },
                };
                let delta = if of.counted {
                    i8::from(value.is_some()).saturating_sub(i8::from(before))
                } else {
                    0
                };
                out.push(MapWrite {
                    node: *node,
                    partition,
                    key: key.clone(),
                    value,
                    locked,
                    created,
                    delta,
                });
            }
        }
    }
    Ok(out)
}
