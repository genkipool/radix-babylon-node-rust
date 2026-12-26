//! The node's state rows turned into the indexer's rows, without I/O. The layouts are the
//! node's own at v1.4.0.0: `substates` keys are `len ‖ hash-prefixed node key ‖ partition ‖
//! sort key` (`SubstateKeyDbCodec`, `SpreadPrefixKeyMapper`), `substate_node_ancestry_records`
//! maps a node id to its versioned parent and root (`SubstateNodeAncestryRecordV1`).

use radix_common::crypto::hash;
use radix_common::prelude::*;
use radixd_index_store::{CREATION_ORDER_UNKNOWN, Table, entity_vault_value};
use radixd_ingest::{
    MAIN_FIELDS_PARTITION, TYPE_INFO_PARTITION, blueprint_types, data_type, entry_parts,
    entry_payload, entry_value, fungible_vault_amount, id_type, is_burned_entry, kv_types,
    metadata_entry, vault_resource,
};
use radixd_ledger_types::{LedgerHashes, decode_identifiers, decode_receipt, is_epoch_change};

mod ancestry;
mod facts;
mod versions;
pub use ancestry::{ancestry_rows, epoch_start_roots};
use facts::map_key;
pub use facts::vault_fact;
pub use versions::*;

/// A row for one of the indexer's tables.
pub type SeedRow = (Table, Vec<u8>, Vec<u8>);

/// `SpreadPrefixKeyMapper::HASHED_PREFIX_LENGTH`.
const HASHED_PREFIX: usize = 20;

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
    /// A finalized subintent's version whose stored identifiers do not decode.
    Identifiers(String),
    /// A finalized subintent (its hash) whose version does not read, or is no user transaction's.
    Subintent(Vec<u8>),
    /// At this version, a mint or burn event that does not decode or totals no ledger holds.
    Supply(u64, radixd_ingest::SupplyError),
    /// At this version, a validator's emission event that does not decode; or totals past 64 bits,
    /// or a malformed row (version 0).
    Uptime(u64, NodeId),
    /// At this version, a receipt whose markers cannot be told: a node it names has no owner, or
    /// a vault no resource, in the seeded rows.
    Markers(u64, radixd_ingest::ChangeError),
    /// A transaction whose badges cannot be told: a rule or a signature that does not read.
    Badges(radixd_indexer::IndexError),
    /// A raw transaction (at this version) that does not decode, or a row of badges as malformed.
    Transaction(u64, String),
    /// A vault whose seeded rows do not tell what it holds and for whom, or a global entity whose
    /// row does not read.
    Holder(NodeId),
}

/// The node, partition and sort key of a `substates` key.
///
/// # Errors
/// [`SeedError::BadSubstateKey`] or [`SeedError::BadNodeKey`].
pub fn split_db_key(key: &[u8]) -> Result<(NodeId, u8, &[u8]), SeedError> {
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

/// An id's entry in its resource's data, there since its mint (a burn leaves a tombstone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataEntry {
    /// The non-fungible resource.
    pub resource: NodeId,
    /// The id's SBOR.
    pub id: Vec<u8>,
    /// The key as stored, where the entry's leaf is read.
    pub sort: Vec<u8>,
    /// Whether the entry is a burned id's tombstone.
    pub burned: bool,
    /// The id's data (`None` when emptied).
    pub payload: Option<Vec<u8>>,
}

/// A key-value store's entry as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KvEntry {
    /// The node that holds the entry.
    pub store: NodeId,
    /// The key's SBOR.
    pub key: Vec<u8>,
    /// The key as stored (behind its hash prefix), where the entry's leaf is read.
    pub sort: Vec<u8>,
    /// The value's payload (`None` when emptied).
    pub value: Option<Vec<u8>>,
    /// Whether the entry can no longer change.
    pub locked: bool,
}

/// An entry of a map collection: what [`VaultFact::Map`] holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapFact {
    /// A key-value store's entry.
    Kv(KvEntry),
    /// A global entity's metadata entry: `store` the entity, `key` the name's SBOR, `value`
    /// the `MetadataValue` SBOR without its version wrapper (`None` when removed).
    Metadata(KvEntry),
    /// An account's resource preference or authorized depositor: `store`
    /// the account, `key` the entry's key SBOR, `value` its SBOR without the version wrapper
    /// (`None` when removed).
    AccountRule {
        /// 66 for a resource preference, 67 for an authorized depositor.
        partition: u8,
        /// The entry.
        entry: KvEntry,
    },
}

/// A schema a node stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaEntry {
    /// The node.
    pub node: NodeId,
    /// The schema's hash, its key.
    pub hash: SchemaHash,
    /// The key as stored, where the schema's leaf is read.
    pub sort: Vec<u8>,
    /// The schema's SBOR.
    pub schema: Vec<u8>,
}

/// What one substate says about a vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultFact {
    /// A vault's balance in attos (little-endian): a fungible amount, or a non-fungible vault's
    /// count of ids.
    Balance {
        /// The vault.
        vault: NodeId,
        /// Its balance.
        attos: [u8; 24],
    },
    /// A vault's resource (fungible or not).
    Resource {
        /// The vault.
        vault: NodeId,
        /// What it holds.
        resource: NodeId,
    },
    /// An id a non-fungible vault holds.
    Id {
        /// The vault.
        vault: NodeId,
        /// The id's SBOR: the entry's map key.
        id: Vec<u8>,
        /// The key as the node stores it (the id behind its hash prefix), where its leaf is read.
        sort: Vec<u8>,
    },
    /// An id's entry in its resource's data.
    Data(DataEntry),
    /// A schema a node stores (its schema partition).
    Schema(SchemaEntry),
    /// The types a package blueprint's interface names.
    BlueprintTypes {
        /// The package.
        package: NodeId,
        /// The blueprint's name.
        blueprint: String,
        /// Each type the interface names, and where its definition is.
        types: Vec<(String, ScopedTypeId)>,
    },
    /// A non-fungible resource's id type, from its main field 0.
    IdType {
        /// The resource.
        resource: NodeId,
        /// What its ids are: integers, strings, bytes or RUIDs.
        id_type: NonFungibleIdType,
    },
    /// A non-fungible resource's data type, from its `TypeInfo`.
    DataType {
        /// The resource.
        resource: NodeId,
        /// The type of its ids' data.
        data_type: GenericSubstitution,
    },
    /// An entry of a map collection, counted and dated by the key-value seed.
    Map(MapFact),
    /// An account's claim in a locker (its account-claims entry).
    LockerClaim {
        /// The locker, the account and the store of its vaults there.
        claim: radixd_ingest::LockerClaim,
        /// The key as stored, where its leaf (the claim's creation) is read.
        sort: Vec<u8>,
    },
    /// A key-value store's key and value types, from its `TypeInfo`.
    KvType {
        /// The store.
        store: NodeId,
        /// Its key's type and its value's.
        types: (GenericSubstitution, GenericSubstitution),
    },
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
    let (node, _, sort) = split_db_key(key)?;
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
    let (node, partition, sort) = split_db_key(key)?;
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
    field_zero_key(vault, MAIN_FIELDS_PARTITION)
}

/// `state_manager::SubstateReference`, mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct SubstateReference(pub NodeId, pub PartitionNumber, pub SubstateKey);

/// `state_manager::SubstateNodeAncestryRecordV1`, mirrored.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct AncestryRecordV1 {
    /// The substate that owns the node.
    pub parent: SubstateReference,
    /// The substate of the global entity above it that the chain of owners ends at.
    pub root: SubstateReference,
}

#[cfg(test)]
#[path = "rules/tests/mod.rs"]
mod tests;
