//! The node's state rows turned into the indexer's rows, without I/O. The layouts are the
//! node's own at v1.4.0.0: `substates` keys are `len ‖ hash-prefixed node key ‖ partition ‖
//! sort key` (`SubstateKeyDbCodec`, `SpreadPrefixKeyMapper`), `substate_node_ancestry_records`
//! maps a node id to its versioned parent and root (`SubstateNodeAncestryRecordV1`).

use radix_common::crypto::hash;
use radix_common::prelude::*;
use radixd_index_store::Table;
use radixd_ingest::{fungible_vault_amount, vault_resource};
use radixd_ledger_types::{LedgerHashes, decode_identifiers, decode_receipt, is_epoch_change};
use sbor::define_single_versioned;

/// A row for one of the indexer's tables.
pub type SeedRow = (Table, Vec<u8>, Vec<u8>);

/// `SpreadPrefixKeyMapper::HASHED_PREFIX_LENGTH`.
const HASHED_PREFIX: usize = 20;
/// A vault's `TypeInfo` field and its balance field: field 0 of partitions 0 and 64.
const TYPE_INFO_PARTITION: u8 = 0;
const MAIN_PARTITION: u8 = 64;
const FIELD_ZERO: &[u8] = &[0];

/// Why a node row cannot be turned into seed rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeedError {
    /// A `substates` key that is not the node's layout.
    BadSubstateKey(Vec<u8>),
    /// A node key whose hash prefix does not match its node id.
    BadNodeKey(Vec<u8>),
    /// A fungible vault balance that does not decode.
    Balance(NodeId),
    /// A vault `TypeInfo` that does not decode, or names no resource of the vault's kind.
    TypeInfo(NodeId),
    /// An ancestry key or record that does not decode, or whose root is not global.
    Ancestry(Vec<u8>),
    /// An epoch-start receipt or its identifiers that do not decode.
    Epoch(String),
}

/// The node, partition and sort key of a `substates` key.
///
/// # Errors
/// [`SeedError::BadSubstateKey`] or [`SeedError::BadNodeKey`].
pub fn substate_key(key: &[u8]) -> Result<(NodeId, u8, &[u8]), SeedError> {
    let bad = || SeedError::BadSubstateKey(key.to_vec());
    let (&len, rest) = key.split_first().ok_or_else(bad)?;
    if usize::from(len) != HASHED_PREFIX + NodeId::LENGTH {
        return Err(bad());
    }
    let (node_key, rest) = rest.split_at_checked(usize::from(len)).ok_or_else(bad)?;
    let (&partition, sort) = rest.split_first().ok_or_else(bad)?;
    let (prefix, plain) = node_key.split_at_checked(HASHED_PREFIX).ok_or_else(bad)?;
    let node: [u8; NodeId::LENGTH] = plain.try_into().map_err(|_| bad())?;
    if hash(plain).0.get(..HASHED_PREFIX) != Some(prefix) {
        return Err(SeedError::BadNodeKey(node_key.to_vec()));
    }
    Ok((NodeId(node), partition, sort))
}

fn attos(amount: Decimal) -> Vec<u8> {
    amount.attos().to_le_bytes().to_vec()
}

/// The row one substate gives, if any: a fungible vault's balance, or a vault's resource.
///
/// # Errors
/// A malformed key, balance or `TypeInfo`.
pub fn substate_row(key: &[u8], value: &[u8]) -> Result<Option<SeedRow>, SeedError> {
    // Cheap filter before the key check: the entity type is the node id's first byte, right
    // after the length and the hash prefix.
    let kind = key
        .get(1 + HASHED_PREFIX)
        .and_then(|b| EntityType::from_repr(*b));
    if !matches!(
        kind,
        Some(EntityType::InternalFungibleVault | EntityType::InternalNonFungibleVault)
    ) {
        return Ok(None);
    }
    let (node, partition, sort) = substate_key(key)?;
    if sort != FIELD_ZERO {
        return Ok(None);
    }
    match (partition, kind) {
        (MAIN_PARTITION, Some(EntityType::InternalFungibleVault)) => {
            let amount =
                fungible_vault_amount(&node, value).map_err(|_| SeedError::Balance(node))?;
            Ok(Some((
                Table::VaultBalance,
                node.as_bytes().to_vec(),
                attos(amount),
            )))
        }
        (TYPE_INFO_PARTITION, _) => {
            let resource = vault_resource(&node, value)
                .ok()
                .flatten()
                .ok_or(SeedError::TypeInfo(node))?;
            Ok(Some((
                Table::VaultResource,
                node.as_bytes().to_vec(),
                resource.as_bytes().to_vec(),
            )))
        }
        _ => Ok(None),
    }
}

/// `state_manager::SubstateReference`, mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct SubstateReference(pub NodeId, pub PartitionNumber, pub SubstateKey);

/// `state_manager::SubstateNodeAncestryRecordV1`, mirrored.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct AncestryRecordV1 {
    pub parent: SubstateReference,
    pub root: SubstateReference,
}

define_single_versioned! {
    #[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
    pub VersionedAncestryRecord(AncestryRecordVersions) => AncestryRecord = AncestryRecordV1
}

/// The rows one ancestry record gives: the node's parent and, for a fungible vault, the
/// owner–resource–vault row. `resource_of` gives a vault's resource as the substates gave it;
/// a fungible vault without one no longer exists, and gives no rows.
///
/// # Errors
/// A malformed record or a root that is not global.
pub fn ancestry_rows(
    key: &[u8],
    value: &[u8],
    resource_of: impl FnOnce(&NodeId) -> Option<NodeId>,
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
        [parent.0.as_bytes(), &[parent.1.0]].concat(),
    )];
    if node.entity_type() == Some(EntityType::InternalFungibleVault) {
        // A record outlives its vault (records are never deleted): no resource, no vault.
        let Some(resource) = resource_of(&node) else {
            return Ok(Vec::new());
        };
        rows.push((
            Table::EntityVault,
            [root.as_bytes(), resource.as_bytes(), node.as_bytes()].concat(),
            Vec::new(),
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

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
