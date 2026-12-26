//! What `/stream/transactions` filters by, a `tx_marker` row for each thing true of a
//! transaction: the Gateway's `ledger_transaction_markers`.

use std::collections::BTreeSet;

use radix_common::prelude::*;
use radixd_index_store::{Marker, VaultEvent};
use radixd_ingest::{
    Ancestry, ChangeError, EntityChanges, NonFungibleChange, affected_entities, entity_changes,
    event_emitters, non_fungible_changes, vault_movements,
};
use radixd_ledger_types::{
    LedgerTransactionOutcome, LedgerTransactionReceipt, TransactionKind, is_epoch_change,
    transaction_kind,
};
use radixd_manifest::{manifest_classes, manifest_uses};

/// Every marker of a committed transaction, for a reader that needs nothing else of it: the
/// follower takes [`receipt_markers`] and [`transaction_markers`] apart.
///
/// # Errors
/// [`ChangeError`] for a receipt whose balance changes do not read, a node whose owner is not
/// known or a vault whose resource is not.
pub fn all_markers(
    raw: &[u8],
    receipt: &LedgerTransactionReceipt,
    ancestry: &Ancestry,
) -> Result<BTreeSet<Marker>, ChangeError> {
    let fungible = entity_changes(receipt, ancestry)?;
    let non_fungible = non_fungible_changes(receipt, ancestry)?;
    let mut out = receipt_markers(receipt, &fungible, &non_fungible, ancestry)?;
    out.extend(transaction_markers(raw, &receipt.outcome));
    Ok(out)
}

/// The markers a transaction's receipt gives. `fungible` and `non_fungible` are its balance
/// changes, by [`radixd_ingest::entity_changes`] and [`radixd_ingest::non_fungible_changes`].
///
/// The consensus manager and the transaction tracker are left out as affected entities, and
/// the consensus manager and XRD as emitters, as the Gateway does: nearly every transaction
/// would name them.
///
/// # Errors
/// [`ChangeError`] for a node whose owner, or a vault whose resource, is not known.
pub fn receipt_markers(
    receipt: &LedgerTransactionReceipt,
    fungible: &[EntityChanges],
    non_fungible: &[NonFungibleChange],
    ancestry: &Ancestry,
) -> Result<BTreeSet<Marker>, ChangeError> {
    let manager = CONSENSUS_MANAGER.into_node_id();
    let tracker = TRANSACTION_TRACKER.into_node_id();
    let xrd = XRD.into_node_id();
    let mut out = BTreeSet::new();
    if is_epoch_change(receipt) {
        out.insert(Marker::EpochChange);
    }
    let affected = affected_entities(receipt, ancestry)?.into_iter();
    out.extend(
        affected
            .filter(|entity| ![manager, tracker].contains(entity))
            .map(|entity| Marker::Affected(entity.0)),
    );
    let emitters = event_emitters(receipt, ancestry)?.into_iter();
    out.extend(
        emitters
            .filter(|entity| ![manager, xrd].contains(entity))
            .map(|entity| Marker::Emitter(entity.0)),
    );
    for movement in vault_movements(receipt, ancestry)? {
        let event = if movement.deposit {
            VaultEvent::Deposit
        } else {
            VaultEvent::Withdrawal
        };
        // A row for each way of asking, so that every question reads one stretch of keys.
        for emitter in [None, Some(movement.owner.0)] {
            for resource in [None, Some(movement.resource.0)] {
                out.insert(Marker::VaultEvent {
                    event,
                    emitter,
                    resource,
                });
            }
        }
    }
    let fungible = fungible.iter().flat_map(|change| change.non_fee.keys());
    let non_fungible = non_fungible.iter().map(|change| &change.resource);
    out.extend(
        fungible
            .chain(non_fungible)
            .map(|resource| Marker::BalanceChange(resource.0)),
    );
    Ok(out)
}

/// The markers a transaction itself gives, before it runs, and how it ended: who sent it, and of
/// a user's, what its manifest is and uses. The classes are kept for a failure too, what it uses
/// only for a success, as the Gateway does.
#[must_use]
pub fn transaction_markers(raw: &[u8], outcome: &LedgerTransactionOutcome) -> BTreeSet<Marker> {
    sender_markers(transaction_kind(raw).as_ref(), outcome)
}

/// [`transaction_markers`] of a transaction already read.
pub(crate) fn sender_markers(
    kind: Option<&TransactionKind>,
    outcome: &LedgerTransactionOutcome,
) -> BTreeSet<Marker> {
    let user = match kind {
        Some(TransactionKind::User(user)) => user,
        Some(TransactionKind::System) => return BTreeSet::from([Marker::System]),
        Some(TransactionKind::RoundUpdate) | None => return BTreeSet::new(),
    };
    let mut out = BTreeSet::from([Marker::User]);
    let classes = manifest_classes(user);
    if let Some(first) = classes.first() {
        out.insert(Marker::MostSpecificClass(first.code()));
    }
    out.extend(classes.iter().map(|class| Marker::Class(class.code())));
    if *outcome != LedgerTransactionOutcome::Success {
        out.insert(Marker::Failed);
        return out;
    }
    let uses = manifest_uses(user).unwrap_or_default();
    let mut add = |nodes: BTreeSet<NodeId>, marker: fn([u8; NodeId::LENGTH]) -> Marker| {
        out.extend(nodes.into_iter().map(|node| marker(node.0)));
    };
    add(uses.deposited_into, Marker::DepositedInto);
    add(uses.withdrawn_from, Marker::WithdrawnFrom);
    add(uses.badges, Marker::Badge);
    add(uses.resources, Marker::Resource);
    add(uses.owner_calls, Marker::OwnerCall);
    out
}
