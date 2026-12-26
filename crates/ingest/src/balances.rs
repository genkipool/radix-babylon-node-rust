//! Vault balances as the signed state changes move them: a fungible vault's amount, and a
//! non-fungible vault's count of ids (the same field, encoded the same).

use radix_common::prelude::*;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

/// A fungible vault's balance field (`FieldSubstate::V1` of the versioned
/// `LiquidFungibleResource`), mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum BalanceField {
    V1(BalanceFieldV1),
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct BalanceFieldV1 {
    payload: VersionedBalance,
    lock_status: LockStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum VersionedBalance {
    V1(Decimal),
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum LockStatus {
    Unlocked,
    Locked,
}

/// The vault's main partition and its balance field.
const MAIN_PARTITION: PartitionNumber = PartitionNumber(64);
const BALANCE_FIELD: u8 = 0;

/// Why the balances of a receipt cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BalanceError {
    /// A vault balance that does not decode.
    Undecodable(NodeId),
    /// A vault balance below zero, which the engine never writes.
    Negative(NodeId),
    /// A delta that does not fit a `Decimal`.
    Overflow(NodeId),
}

fn amount(node: &NodeId, bytes: &[u8]) -> Result<Decimal, BalanceError> {
    match scrypto_decode::<BalanceField>(bytes) {
        Ok(BalanceField::V1(BalanceFieldV1 {
            payload: VersionedBalance::V1(amount),
            ..
        })) if !amount.is_negative() => Ok(amount),
        // The engine never leaves a vault below zero: such a balance is not one.
        Ok(_) => Err(BalanceError::Negative(*node)),
        Err(_) => Err(BalanceError::Undecodable(*node)),
    }
}

/// The balance a fungible vault's balance field (partition 64, field 0) holds, as stored.
///
/// # Errors
/// [`BalanceError::Undecodable`] when the bytes are not that field.
pub fn fungible_vault_amount(node: &NodeId, bytes: &[u8]) -> Result<Decimal, BalanceError> {
    amount(node, bytes)
}

/// A fungible vault's balance before and after a transaction (`None`: the vault did not exist).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VaultChange {
    /// The balance before it.
    pub previous: Option<Decimal>,
    /// The balance after it.
    pub new: Option<Decimal>,
}

impl VaultChange {
    /// New minus previous, counting a missing side as zero.
    ///
    /// # Errors
    /// The vault's id, when the difference overflows.
    pub fn delta(&self, vault: &NodeId) -> Result<Decimal, BalanceError> {
        let zero = Decimal::ZERO;
        self.new
            .unwrap_or(zero)
            .checked_sub(self.previous.unwrap_or(zero))
            .ok_or(BalanceError::Overflow(*vault))
    }
}

/// Every fungible vault balance a transaction wrote, before and after. A vault's partition
/// dropped whole is not listed: the engine only drops empty vaults.
///
/// # Errors
/// A balance that does not decode.
pub fn fungible_vault_changes(
    receipt: &LedgerTransactionReceipt,
) -> Result<IndexMap<NodeId, VaultChange>, BalanceError> {
    vault_changes(receipt, |t| t == EntityType::InternalFungibleVault)
}

/// Every non-fungible vault's count of ids a transaction wrote, before and after (its balance
/// field: `LiquidNonFungibleVault` is as transparent as `LiquidFungibleResource`).
///
/// # Errors
/// A balance that does not decode.
pub fn non_fungible_vault_changes(
    receipt: &LedgerTransactionReceipt,
) -> Result<IndexMap<NodeId, VaultChange>, BalanceError> {
    vault_changes(receipt, |t| t == EntityType::InternalNonFungibleVault)
}

fn vault_changes(
    receipt: &LedgerTransactionReceipt,
    kind: impl Fn(EntityType) -> bool,
) -> Result<IndexMap<NodeId, VaultChange>, BalanceError> {
    let mut changes = index_map_new();
    for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if !node.entity_type().is_some_and(&kind) {
            continue;
        }
        let Some(fields) = partitions.get(&MAIN_PARTITION) else {
            continue;
        };
        let Some(change) = fields.get(&SubstateKey::Field(BALANCE_FIELD)) else {
            continue;
        };
        let change = match change {
            SubstateChangeAction::Create { new } => VaultChange {
                previous: None,
                new: Some(amount(node, new)?),
            },
            SubstateChangeAction::Update { new, previous } => VaultChange {
                previous: Some(amount(node, previous)?),
                new: Some(amount(node, new)?),
            },
            SubstateChangeAction::Delete { previous } => VaultChange {
                previous: Some(amount(node, previous)?),
                new: None,
            },
        };
        changes.insert(*node, change);
    }
    Ok(changes)
}

/// The vaults, fungible and non-fungible, a receipt creates, each with its place among them in
/// the receipt's order: the order the Gateway gives them ids in, which breaks its ties of
/// first-seen version.
///
/// # Errors
/// A balance substate that does not decode.
pub fn vault_creation_order(
    receipt: &LedgerTransactionReceipt,
) -> Result<IndexMap<NodeId, u32>, BalanceError> {
    let mut order = index_map_new();
    let any_vault = |t| {
        matches!(
            t,
            EntityType::InternalFungibleVault | EntityType::InternalNonFungibleVault
        )
    };
    for (vault, change) in vault_changes(receipt, any_vault)? {
        if change.previous.is_none() && change.new.is_some() {
            let place = u32::try_from(order.len()).unwrap_or(u32::MAX - 1);
            order.insert(vault, place);
        }
    }
    Ok(order)
}

/// The non-fungible vaults whose contents a transaction wrote (their amount field or their
/// collection of ids); the node lists their owners among the entities whose balances changed.
#[must_use]
pub fn non_fungible_vaults_touched(receipt: &LedgerTransactionReceipt) -> IndexSet<NodeId> {
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .iter()
        .filter(|(node, partitions)| {
            node.entity_type() == Some(EntityType::InternalNonFungibleVault)
                && partitions.keys().any(|p| p.0 >= MAIN_PARTITION.0)
        })
        .map(|(node, _)| *node)
        .collect()
}

/// How much each fungible vault's balance moved in a transaction; vaults that did not move are
/// left out.
///
/// # Errors
/// A balance that does not decode, or a delta that overflows.
pub fn fungible_vault_deltas(
    receipt: &LedgerTransactionReceipt,
) -> Result<IndexMap<NodeId, Decimal>, BalanceError> {
    let mut deltas = index_map_new();
    for (vault, change) in fungible_vault_changes(receipt)? {
        let delta = change.delta(&vault)?;
        if !delta.is_zero() {
            deltas.insert(vault, delta);
        }
    }
    Ok(deltas)
}

#[cfg(test)]
#[path = "balances_tests.rs"]
mod tests;

/// Model-checked with Kani (`cargo kani -p radixd-ingest`): every pair of balances the engine
/// can write, not a sample.
#[cfg(kani)]
mod proofs {
    use super::*;

    /// Any balance a vault can hold: a `Decimal` that is not negative.
    fn balance() -> Decimal {
        let attos = Decimal::from_attos(I192::from_digits(kani::any()));
        kani::assume(!attos.is_negative());
        attos
    }

    fn side() -> Option<Decimal> {
        if kani::any() { Some(balance()) } else { None }
    }

    /// Two balances never overflow their difference, and the previous balance plus the delta is
    /// the new one (a vault that appears or goes counts as zero on that side).
    #[kani::proof]
    fn a_delta_never_overflows_and_adds_back() {
        let change = VaultChange {
            previous: side(),
            new: side(),
        };
        let vault = NodeId([0; NodeId::LENGTH]);
        let Ok(delta) = change.delta(&vault) else {
            panic!("the delta of two balances overflowed");
        };
        let zero = Decimal::ZERO;
        assert_eq!(
            change.previous.unwrap_or(zero).checked_add(delta),
            Some(change.new.unwrap_or(zero))
        );
    }
}
