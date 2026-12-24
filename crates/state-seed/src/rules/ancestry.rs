//! Rows from ancestry records, epoch roots and balance changes in receipts.
use super::*;

/// The rows one ancestry record gives: the node's parent and, for a vault, the
/// owner–resource–vault row with the vault's creation version (its place in that transaction
/// is left unknown here; the seed reads it from the receipt afterwards). `resource_of` gives a
/// vault's resource as the substates gave it (a vault without one no longer exists, and gives
/// no rows); `created_at` reads its creation version.
///
/// # Errors
/// A malformed record, a root that is not global, or `created_at`'s.
pub fn ancestry_rows(
    key: &[u8],
    value: &[u8],
    resource_of: impl FnOnce(&NodeId) -> Option<NodeId>,
    created_at: impl FnOnce(&NodeId) -> Result<u64, SeedError>,
) -> Result<Vec<SeedRow>, SeedError> {
    let bad = || SeedError::Ancestry(key.to_vec());
    let node = NodeId(key.try_into().map_err(|_| bad())?);
    let record = scrypto_decode::<VersionedAncestryRecord>(value)
        .map_err(|_| bad())?
        .fully_update_and_into_latest_version();
    let root = record.root.0;
    if !root.is_global() {
        return Err(bad());
    }
    let parent = record.parent;
    let mut rows = vec![(
        Table::Parent,
        node.as_bytes().to_vec(),
        radixd_index_store::parent_value(parent.0.as_bytes(), parent.1.0),
    )];
    if matches!(
        node.entity_type(),
        Some(EntityType::InternalFungibleVault | EntityType::InternalNonFungibleVault)
    ) {
        // A record outlives its vault (records are never deleted): no resource, no vault.
        let Some(resource) = resource_of(&node) else {
            return Ok(Vec::new());
        };
        rows.push((
            Table::EntityVault,
            radixd_index_store::entity_vault_key(
                root.as_bytes(),
                resource.as_bytes(),
                node.as_bytes(),
            ),
            entity_vault_value(created_at(&node)?, CREATION_ORDER_UNKNOWN),
        ));
    }
    Ok(rows)
}

/// The roots after the transaction whose receipt and identifiers these are, when it ends an
/// epoch (verification can restart right after it).
///
/// # Errors
/// Bytes that do not decode.
pub fn epoch_start_roots(
    receipt: &[u8],
    identifiers: &[u8],
) -> Result<Option<LedgerHashes>, SeedError> {
    let receipt = decode_receipt(receipt).map_err(|e| SeedError::Epoch(format!("{e:?}")))?;
    if !is_epoch_change(&receipt) {
        return Ok(None);
    }
    let ids = decode_identifiers(identifiers).map_err(|e| SeedError::Epoch(format!("{e:?}")))?;
    Ok(Some(ids.resultant_ledger_hashes))
}

/// Whether a receipt changes a vault's balance field (created or updated): what the
/// Gateway counts as the vault's balance being updated. A rewrite with an unchanged value is
/// not in the receipt, though the state tree's leaf counts it.
#[must_use]
pub fn balance_changed_in(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    vault: &NodeId,
) -> bool {
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .get(vault)
        .and_then(|partitions| partitions.get(&PartitionNumber(MAIN_PARTITION)))
        .and_then(|fields| fields.get(&SubstateKey::Field(0)))
        .is_some_and(|change| {
            !matches!(
                change,
                radixd_ledger_types::SubstateChangeAction::Delete { .. }
            )
        })
}
