//! One partition's changes in a receipt, for the nodes of one kind: the walk most readers of a
//! receipt start with.

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

/// The changes to `partition` of every node of type `kind`, in the receipt's order; a node whose
/// partition did not change is left out.
pub(crate) fn changes_in(
    receipt: &LedgerTransactionReceipt,
    kind: EntityType,
    partition: PartitionNumber,
) -> impl Iterator<Item = (&NodeId, &IndexMap<SubstateKey, SubstateChangeAction>)> {
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .iter()
        .filter(move |(node, _)| node.entity_type() == Some(kind))
        .filter_map(move |(node, partitions)| Some((node, partitions.get(&partition)?)))
}

/// The written value of a create or an update; `None` for a delete.
pub(crate) fn written(change: &SubstateChangeAction) -> Option<&Vec<u8>> {
    match change {
        SubstateChangeAction::Create { new } | SubstateChangeAction::Update { new, .. } => {
            Some(new)
        }
        SubstateChangeAction::Delete { .. } => None,
    }
}
