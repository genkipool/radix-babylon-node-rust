//! The node's state rows turned into the indexer's rows, without I/O. The layouts are the
//! node's own at v1.4.0.0: `substates` keys are `len ‖ hash-prefixed node key ‖ partition ‖
//! sort key` (`SubstateKeyDbCodec`, `SpreadPrefixKeyMapper`), `substate_node_ancestry_records`
//! maps a node id to its versioned parent and root (`SubstateNodeAncestryRecordV1`).

use radix_common::crypto::hash;
use radix_common::prelude::*;
use radixd_index_store::{CREATION_ORDER_UNKNOWN, Table, entity_vault_value};
use radixd_ingest::{
    blueprint_types, data_type, entry_parts, entry_payload, entry_value, fungible_vault_amount,
    id_type, is_burned_entry, kv_types, metadata_entry, vault_resource,
};
use radixd_ledger_types::{LedgerHashes, decode_identifiers, decode_receipt, is_epoch_change};
use sbor::define_single_versioned;

/// A row for one of the indexer's tables.
pub type SeedRow = (Table, Vec<u8>, Vec<u8>);

/// `SpreadPrefixKeyMapper::HASHED_PREFIX_LENGTH`.
const HASHED_PREFIX: usize = 20;
/// A vault's `TypeInfo` field and its balance field: field 0 of partitions 0 and 64.
const TYPE_INFO_PARTITION: u8 = 0;
const MAIN_PARTITION: u8 = 64;
/// A non-fungible vault's index of the ids it holds.
pub const ID_INDEX_PARTITION: u8 = 65;
/// A non-fungible resource's data: one key-value entry per id, a burned one's empty and locked.
pub const NF_DATA_PARTITION: u8 = 65;
const FIELD_ZERO: &[u8] = &[0];

/// Why a node row cannot be turned into seed rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeedError {
    /// A `substates` key that is not the node's layout.
    BadSubstateKey(Vec<u8>),
    /// A node key whose hash prefix does not match its node id.
    BadNodeKey(Vec<u8>),
    /// A vault balance (a fungible amount or a count of ids) that does not decode.
    Balance(NodeId),
    /// A non-fungible vault's id key whose hash prefix does not match it.
    BadIdKey(NodeId),
    /// A vault `TypeInfo` that does not decode, or names no resource of the vault's kind.
    TypeInfo(NodeId),
    /// An ancestry key or record that does not decode, or whose root is not global.
    Ancestry(Vec<u8>),
    /// An epoch-start receipt or its identifiers that do not decode.
    Epoch(String),
    /// A substate the state tree at the tip has no leaf for, or a tree node that does not decode.
    Tree(String),
    /// A stored receipt that does not decode.
    Receipt(String),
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

/// An id's entry in its resource's data, there since its mint (a burn leaves a tombstone,
/// `burned`): `id` its SBOR, `sort` the key as stored, `payload` its value (`None` when
/// emptied).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataEntry {
    pub resource: NodeId,
    pub id: Vec<u8>,
    pub sort: Vec<u8>,
    pub burned: bool,
    pub payload: Option<Vec<u8>>,
}

/// A key-value store's entry as it stands: `key` its SBOR, `sort` the key as stored (behind
/// its hash prefix), `value` its payload (`None` when emptied).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KvEntry {
    pub store: NodeId,
    pub key: Vec<u8>,
    pub sort: Vec<u8>,
    pub value: Option<Vec<u8>>,
    pub locked: bool,
}

/// What one substate says about a vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultFact {
    /// A vault's balance in attos (little-endian): a fungible amount, or a non-fungible vault's
    /// count of ids.
    Balance { vault: NodeId, attos: [u8; 24] },
    /// A vault's resource (fungible or not).
    Resource { vault: NodeId, resource: NodeId },
    /// An id a non-fungible vault holds: `id` is its SBOR (the map key), `sort` the key as the
    /// node stores it (the id behind its hash prefix), where its state-tree leaf is read.
    Id {
        vault: NodeId,
        id: Vec<u8>,
        sort: Vec<u8>,
    },
    /// An id's entry in its resource's data.
    Data(DataEntry),
    /// A schema a node stores (its schema partition), as SBOR.
    Schema {
        node: NodeId,
        hash: SchemaHash,
        schema: Vec<u8>,
    },
    /// The types a package blueprint's interface names.
    BlueprintTypes {
        package: NodeId,
        blueprint: String,
        types: Vec<(String, ScopedTypeId)>,
    },
    /// A non-fungible resource's id type, from its main field 0.
    IdType {
        resource: NodeId,
        id_type: NonFungibleIdType,
    },
    /// A non-fungible resource's data type, from its `TypeInfo`.
    DataType {
        resource: NodeId,
        data_type: GenericSubstitution,
    },
    /// A key-value store's entry.
    Kv(KvEntry),
    /// A global entity's metadata entry: `store` the entity, `key` the name's SBOR, `value`
    /// the `MetadataValue` SBOR without its version wrapper (`None` when removed).
    Metadata(KvEntry),
    /// An account's resource preference or authorized depositor (`partition`, 66 or 67): `store`
    /// the account, `key` the entry's key SBOR, `value` its SBOR without the version wrapper
    /// (`None` when removed).
    AccountRule { partition: u8, entry: KvEntry },
    /// An account's claim in a locker (its account-claims entry): `sort` the key as stored,
    /// where its leaf (the claim's creation) is read.
    LockerClaim {
        claim: radixd_ingest::LockerClaim,
        sort: Vec<u8>,
    },
    /// A key-value store's key and value types, from its `TypeInfo`.
    KvType {
        store: NodeId,
        types: (GenericSubstitution, GenericSubstitution),
    },
}

/// A key-value store's substate: its type, or one of its entries.
fn kv_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (store, partition, sort) = substate_key(key)?;
    if partition == TYPE_INFO_PARTITION && sort == FIELD_ZERO {
        return Ok(kv_types(value).map(|types| VaultFact::KvType { store, types }));
    }
    if partition != MAIN_PARTITION {
        return Ok(None);
    }
    let bad = || SeedError::BadIdKey(store);
    let (prefix, key) = sort.split_at_checked(HASHED_PREFIX).ok_or_else(bad)?;
    if hash(key).0.get(..HASHED_PREFIX) != Some(prefix) {
        return Err(bad());
    }
    let (value, locked) = entry_parts(value).map_err(|_| bad())?;
    Ok(Some(VaultFact::Kv(KvEntry {
        store,
        key: key.to_vec(),
        sort: sort.to_vec(),
        value,
        locked,
    })))
}

/// A locker's account-claims entry (an entry of another shape gives nothing).
fn locker_claim_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (locker, _, sort) = substate_key(key)?;
    let account_key = map_key(locker, sort)?;
    Ok(
        radixd_ingest::locker_claim(locker, account_key, value).map(|claim| {
            VaultFact::LockerClaim {
                claim,
                sort: sort.to_vec(),
            }
        }),
    )
}

/// A global entity's metadata entry.
fn metadata_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (entity, _, sort) = substate_key(key)?;
    let key = map_key(entity, sort)?;
    let (value, locked) = metadata_entry(value).map_err(|_| SeedError::BadIdKey(entity))?;
    Ok(Some(VaultFact::Metadata(KvEntry {
        store: entity,
        key: key.to_vec(),
        sort: sort.to_vec(),
        value,
        locked,
    })))
}

/// An account's resource preference or authorized depositor.
fn account_rule_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (account, partition, sort) = substate_key(key)?;
    let key = map_key(account, sort)?;
    let (value, locked) = metadata_entry(value).map_err(|_| SeedError::BadIdKey(account))?;
    Ok(Some(VaultFact::AccountRule {
        partition,
        entry: KvEntry {
            store: account,
            key: key.to_vec(),
            sort: sort.to_vec(),
            value,
            locked,
        },
    }))
}

/// The global entity whose `TypeInfo` (field 0 of partition 0, written when it is created)
/// this substate is, if it is one.
///
/// # Errors
/// A malformed key.
pub fn global_entity(key: &[u8]) -> Result<Option<NodeId>, SeedError> {
    let kind = key
        .get(1 + HASHED_PREFIX)
        .and_then(|b| EntityType::from_repr(*b));
    let partition = key.get(1 + HASHED_PREFIX + NodeId::LENGTH).copied();
    if partition != Some(TYPE_INFO_PARTITION) || !kind.is_some_and(|k| k.is_global()) {
        return Ok(None);
    }
    let (node, _, sort) = substate_key(key)?;
    Ok((sort == FIELD_ZERO).then_some(node))
}

/// A substate entity details read: its node, partition, key as the index keeps it, and sort
/// key as the node stores it (where its leaf is read).
pub type DetailsSubstate = (NodeId, u8, Vec<u8>, Vec<u8>);

/// The substate entity details read (see `radixd_ingest::kept`) this key is, if any.
///
/// # Errors
/// A malformed key.
pub fn details_substate(key: &[u8]) -> Result<Option<DetailsSubstate>, SeedError> {
    let kind = key
        .get(1 + HASHED_PREFIX)
        .and_then(|b| EntityType::from_repr(*b));
    let partition_byte = key.get(1 + HASHED_PREFIX + NodeId::LENGTH).copied();
    let (Some(kind), Some(partition)) = (kind, partition_byte) else {
        return Ok(None);
    };
    let package_collection = kind == EntityType::GlobalPackage && partition > 64;
    if !kind.is_global() || !(matches!(partition, 0 | 3..=6 | 64) || package_collection) {
        return Ok(None);
    }
    let (node, partition, sort) = substate_key(key)?;
    // Maps: method royalties, role rules, and a package's collections; the rest are fields.
    let is_map = matches!(partition, 4 | 6) || partition > 64;
    let substate = if is_map {
        SubstateKey::Map(map_key(node, sort)?.to_vec())
    } else {
        match sort {
            [n] => SubstateKey::Field(*n),
            // A collection where fields would be (an account locker's partition 64).
            _ => return Ok(None),
        }
    };
    if !radixd_ingest::kept(&node, partition, &substate) {
        return Ok(None);
    }
    let Some(kept_key) = radixd_ingest::substate_key_bytes(&substate) else {
        return Ok(None);
    };
    Ok(Some((node, partition, kept_key, sort.to_vec())))
}

/// The vault fact one substate gives, if any.
///
/// # Errors
/// A malformed key, balance or `TypeInfo`.
pub fn vault_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    // Cheap filter before the key check: the entity type is the node id's first byte, right
    // after the length and the hash prefix.
    let kind = key
        .get(1 + HASHED_PREFIX)
        .and_then(|b| EntityType::from_repr(*b));
    let partition_byte = key.get(1 + HASHED_PREFIX + NodeId::LENGTH).copied();
    if partition_byte == Some(radixd_ingest::SCHEMAS_PARTITION) {
        return schema_fact(key, value);
    }
    if kind == Some(EntityType::GlobalPackage)
        && partition_byte == Some(radixd_ingest::BLUEPRINT_DEFINITIONS_PARTITION)
    {
        return blueprint_fact(key, value);
    }
    if kind == Some(EntityType::InternalKeyValueStore) {
        return kv_fact(key, value);
    }
    if kind == Some(EntityType::GlobalAccountLocker)
        && partition_byte == Some(radixd_ingest::ACCOUNT_CLAIMS_PARTITION)
    {
        return locker_claim_fact(key, value);
    }
    if partition_byte == Some(radixd_ingest::METADATA_PARTITION)
        && kind.is_some_and(|k| k.is_global())
    {
        return metadata_fact(key, value);
    }
    if matches!(
        partition_byte,
        Some(
            radixd_ingest::RESOURCE_PREFERENCES_PARTITION
                | radixd_ingest::AUTHORIZED_DEPOSITORS_PARTITION
        )
    ) && matches!(
        kind,
        Some(
            EntityType::GlobalAccount
                | EntityType::GlobalPreallocatedSecp256k1Account
                | EntityType::GlobalPreallocatedEd25519Account
        )
    ) {
        return account_rule_fact(key, value);
    }
    if !matches!(
        kind,
        Some(
            EntityType::InternalFungibleVault
                | EntityType::InternalNonFungibleVault
                | EntityType::GlobalNonFungibleResourceManager
        )
    ) {
        return Ok(None);
    }
    let (node, partition, sort) = substate_key(key)?;
    if kind == Some(EntityType::GlobalNonFungibleResourceManager) {
        if partition == TYPE_INFO_PARTITION && sort == FIELD_ZERO {
            return Ok(data_type(value).map(|data_type| VaultFact::DataType {
                resource: node,
                data_type,
            }));
        }
        if partition == MAIN_PARTITION && sort == FIELD_ZERO {
            return Ok(id_type(value).map(|id_type| VaultFact::IdType {
                resource: node,
                id_type,
            }));
        }
        if partition != NF_DATA_PARTITION {
            return Ok(None);
        }
        let (prefix, id) = sort
            .split_at_checked(HASHED_PREFIX)
            .ok_or(SeedError::BadIdKey(node))?;
        if hash(id).0.get(..HASHED_PREFIX) != Some(prefix) {
            return Err(SeedError::BadIdKey(node));
        }
        return Ok(Some(VaultFact::Data(DataEntry {
            resource: node,
            id: id.to_vec(),
            sort: sort.to_vec(),
            burned: is_burned_entry(value),
            payload: entry_payload(value).map_err(|_| SeedError::BadIdKey(node))?,
        })));
    }
    if partition == ID_INDEX_PARTITION && kind == Some(EntityType::InternalNonFungibleVault) {
        let (prefix, id) = sort
            .split_at_checked(HASHED_PREFIX)
            .ok_or(SeedError::BadIdKey(node))?;
        if hash(id).0.get(..HASHED_PREFIX) != Some(prefix) {
            return Err(SeedError::BadIdKey(node));
        }
        return Ok(Some(VaultFact::Id {
            vault: node,
            id: id.to_vec(),
            sort: sort.to_vec(),
        }));
    }
    if sort != FIELD_ZERO {
        return Ok(None);
    }
    match (partition, kind) {
        // The two balance fields encode the same (both liquid resources are transparent).
        (MAIN_PARTITION, _) => {
            let amount =
                fungible_vault_amount(&node, value).map_err(|_| SeedError::Balance(node))?;
            Ok(Some(VaultFact::Balance {
                vault: node,
                attos: amount.attos().to_le_bytes(),
            }))
        }
        (TYPE_INFO_PARTITION, _) => {
            let resource = vault_resource(&node, value)
                .ok()
                .flatten()
                .ok_or(SeedError::TypeInfo(node))?;
            Ok(Some(VaultFact::Resource {
                vault: node,
                resource,
            }))
        }
        _ => Ok(None),
    }
}

/// A map entry's key behind its hash prefix, checked.
fn map_key(node: NodeId, sort: &[u8]) -> Result<&[u8], SeedError> {
    let (prefix, key) = sort
        .split_at_checked(HASHED_PREFIX)
        .ok_or(SeedError::BadIdKey(node))?;
    if hash(key).0.get(..HASHED_PREFIX) != Some(prefix) {
        return Err(SeedError::BadIdKey(node));
    }
    Ok(key)
}

/// A schema partition's entry: the schema under its hash. Entries that are not one (an empty
/// entry, another key) give nothing.
fn schema_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (node, _, sort) = substate_key(key)?;
    let Ok(hash) = scrypto_decode::<SchemaHash>(map_key(node, sort)?) else {
        return Ok(None);
    };
    Ok(entry_value(value).map(|schema| VaultFact::Schema { node, hash, schema }))
}

/// A package's blueprint definition: the types its interface names.
fn blueprint_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (package, _, sort) = substate_key(key)?;
    let Ok(version_key) = scrypto_decode::<
        radix_engine_interface::blueprints::package::BlueprintVersionKey,
    >(map_key(package, sort)?) else {
        return Ok(None);
    };
    Ok(Some(VaultFact::BlueprintTypes {
        package,
        blueprint: version_key.blueprint,
        types: blueprint_types(value),
    }))
}

/// The `substates` key of field 0 of `partition` of `node` (the tree is keyed the same way).
#[must_use]
pub fn field_zero_key(node: &NodeId, partition: u8) -> (Vec<u8>, u8, Vec<u8>) {
    (node_key(node), partition, FIELD_ZERO.to_vec())
}

/// A node's key as the node's database and state tree hold it: behind its hash prefix.
#[must_use]
pub fn node_key(node: &NodeId) -> Vec<u8> {
    let prefix = hash(node.as_bytes());
    [
        prefix.0.get(..HASHED_PREFIX).unwrap_or_default(),
        node.as_bytes(),
    ]
    .concat()
}

/// Where a vault's creation version is read: its `TypeInfo`, written once when it is created.
#[must_use]
pub fn creation_leaf(vault: &NodeId) -> (Vec<u8>, u8, Vec<u8>) {
    field_zero_key(vault, TYPE_INFO_PARTITION)
}

/// Where a vault's last balance change is read: its balance field.
#[must_use]
pub fn balance_leaf(vault: &NodeId) -> (Vec<u8>, u8, Vec<u8>) {
    field_zero_key(vault, MAIN_PARTITION)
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
        [parent.0.as_bytes(), &[parent.1.0]].concat(),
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
            [root.as_bytes(), resource.as_bytes(), node.as_bytes()].concat(),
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

#[cfg(test)]
#[path = "rules/tests/mod.rs"]
mod tests;
