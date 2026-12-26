//! Fungible balance changes per global entity, split into fee and non-fee parts exactly as the
//! node's LTS stream does (`core-api-server` `conversions/lts.rs`, `FeePaymentComputer`), but
//! from the signed receipt and the ancestry instead of the node's local execution.

use radix_common::prelude::*;
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::{
    Ancestry, BalanceError, FeeError, fungible_vault_deltas, network_fee_shares,
    non_fungible_vaults_touched, paying_vaults,
};

/// The kinds of fee movement the node reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FeeKind {
    /// What an entity's vaults paid (negative).
    FeePayment,
    /// The network's share of the fee, to the consensus manager.
    FeeDistributed,
    /// The tip's share, to the consensus manager.
    TipDistributed,
    /// A royalty, to the package or component that charges it.
    RoyaltyDistributed,
}

/// One global entity's fungible changes in a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityChanges {
    /// The global entity.
    pub entity: NodeId,
    /// XRD fee movements, in the node's order.
    pub fee: Vec<(FeeKind, Decimal)>,
    /// What is left per resource once fees are taken out.
    pub non_fee: IndexMap<NodeId, Decimal>,
}

/// Why a receipt's entity changes cannot be computed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeError {
    /// A vault's balance that does not read.
    Balance(BalanceError),
    /// A fee that does not read.
    Fee(FeeError),
    /// A node whose global owner is not known (not seen created, not seeded).
    UnknownOwner(NodeId),
    /// A vault whose resource is not known.
    UnknownResource(NodeId),
    /// A non-fungible vault's id key that does not decode.
    UndecodableId(NodeId),
    /// A sum no `Decimal` holds.
    Overflow,
}

fn add(
    map: &mut IndexMap<NodeId, Decimal>,
    key: NodeId,
    amount: Decimal,
) -> Result<(), ChangeError> {
    let entry = map.entry(key).or_insert(Decimal::ZERO);
    *entry = entry.checked_add(amount).ok_or(ChangeError::Overflow)?;
    Ok(())
}

/// The node's `fungible_entity_balance_changes` for one transaction.
///
/// # Errors
/// Any of [`ChangeError`].
pub fn entity_changes(
    receipt: &LedgerTransactionReceipt,
    ancestry: &Ancestry,
) -> Result<Vec<EntityChanges>, ChangeError> {
    let xrd = XRD.into_node_id();
    let mut totals: IndexMap<NodeId, IndexMap<NodeId, Decimal>> = index_map_new();
    let mut royalties: IndexMap<NodeId, Decimal> = index_map_new();
    for (vault, delta) in fungible_vault_deltas(receipt).map_err(ChangeError::Balance)? {
        let root = ancestry
            .global_root(&vault)
            .ok_or(ChangeError::UnknownOwner(vault))?;
        let resource = ancestry
            .resource_of(&vault)
            .ok_or(ChangeError::UnknownResource(vault))?;
        add(
            totals.entry(root).or_insert_with(index_map_new),
            resource,
            delta,
        )?;
        if ancestry.is_royalty_vault(&vault) && delta.is_positive() {
            add(&mut royalties, root, delta)?;
        }
    }
    let mut relevant: IndexSet<NodeId> = totals.keys().copied().collect();
    for vault in non_fungible_vaults_touched(receipt) {
        relevant.insert(
            ancestry
                .global_root(&vault)
                .ok_or(ChangeError::UnknownOwner(vault))?,
        );
    }
    let mut fees: IndexMap<NodeId, Vec<(FeeKind, Decimal)>> = index_map_new();
    let mut record = |entity: NodeId, kind: FeeKind, amount: Decimal| {
        if !amount.is_zero() {
            relevant.insert(entity);
            fees.entry(entity).or_default().push((kind, amount));
        }
    };
    let mut payments: IndexMap<NodeId, Decimal> = index_map_new();
    for (vault, paid) in paying_vaults(receipt).map_err(ChangeError::Fee)? {
        let root = ancestry
            .global_root(&vault)
            .ok_or(ChangeError::UnknownOwner(vault))?;
        let entry = payments.entry(root).or_insert(Decimal::ZERO);
        *entry = entry.checked_sub(paid).ok_or(ChangeError::Overflow)?;
    }
    for (payer, change) in payments {
        record(payer, FeeKind::FeePayment, change);
    }
    let (distributed, tip) = network_fee_shares(receipt).map_err(ChangeError::Fee)?;
    let consensus_manager = CONSENSUS_MANAGER.into_node_id();
    record(consensus_manager, FeeKind::FeeDistributed, distributed);
    record(consensus_manager, FeeKind::TipDistributed, tip);
    for (recipient, amount) in royalties {
        record(recipient, FeeKind::RoyaltyDistributed, amount);
    }
    let mut out = Vec::with_capacity(relevant.len());
    for entity in relevant {
        let fee = fees.swap_remove(&entity).unwrap_or_default();
        let fee_total = fee
            .iter()
            .try_fold(Decimal::ZERO, |sum, (_, a)| sum.checked_add(*a))
            .ok_or(ChangeError::Overflow)?;
        let mut non_fee = index_map_new();
        let changes = totals.get(&entity);
        for (resource, change) in changes.into_iter().flatten() {
            if *resource == xrd {
                let rest = change.checked_sub(fee_total).ok_or(ChangeError::Overflow)?;
                if !rest.is_zero() {
                    non_fee.insert(*resource, rest);
                }
            } else {
                non_fee.insert(*resource, *change);
            }
        }
        if !fee_total.is_zero() && !changes.is_some_and(|c| c.contains_key(&xrd)) {
            non_fee.insert(xrd, fee_total.checked_neg().ok_or(ChangeError::Overflow)?);
        }
        out.push(EntityChanges {
            entity,
            fee,
            non_fee,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "entity_changes_tests.rs"]
mod tests;
