//! The schema, data and key-value writes a transaction's receipt makes.

use super::*;

/// One write to a key-value store's entry, from a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KvWrite {
    pub store: NodeId,
    /// The key's SBOR (with its prefix).
    pub key: Vec<u8>,
    /// The value after the write; `None` when the entry was removed or emptied.
    pub value: Option<Vec<u8>>,
    pub locked: bool,
    /// The entry's substate was created by this write (a key seen for the first time, unless
    /// it was removed before).
    pub created: bool,
    /// The change in the store's count of entries holding a value: -1, 0 or 1.
    pub delta: i8,
}

/// What one transaction wrote to key-value stores, in the receipt's order.
///
/// # Errors
/// An entry whose key is not a map key or whose value is not an entry.
pub fn kv_writes(receipt: &LedgerTransactionReceipt) -> Result<Vec<KvWrite>, ChangeError> {
    let mut out = Vec::new();
    for (store, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if store.entity_type() != Some(EntityType::InternalKeyValueStore) {
            continue;
        }
        let Some(entries) = partitions.get(&PartitionNumber(KV_ENTRIES_PARTITION)) else {
            continue;
        };
        let bad = || ChangeError::UndecodableId(*store);
        let held = |bytes: &[u8]| {
            entry_parts(bytes)
                .map(|(p, _)| p.is_some())
                .map_err(|_| bad())
        };
        for (key, change) in entries {
            let SubstateKey::Map(key) = key else {
                return Err(bad());
            };
            let (value, locked, created, before) = match change {
                SubstateChangeAction::Create { new } => {
                    let (value, locked) = entry_parts(new).map_err(|_| bad())?;
                    (value, locked, true, false)
                }
                SubstateChangeAction::Update { new, previous } => {
                    let (value, locked) = entry_parts(new).map_err(|_| bad())?;
                    (value, locked, false, held(previous)?)
                }
                SubstateChangeAction::Delete { previous } => (None, false, false, held(previous)?),
            };
            let delta = i8::from(value.is_some()) - i8::from(before);
            out.push(KvWrite {
                store: *store,
                key: key.clone(),
                value,
                locked,
                created,
                delta,
            });
        }
    }
    Ok(out)
}

/// The written value of a create or an update; `None` for a delete.
fn written(change: &SubstateChangeAction) -> Option<&Vec<u8>> {
    match change {
        SubstateChangeAction::Create { new } | SubstateChangeAction::Update { new, .. } => {
            Some(new)
        }
        SubstateChangeAction::Delete { .. } => None,
    }
}

/// What one transaction wrote to non-fungible data: (resource, id's SBOR key, payload or
/// `None` when the entry was emptied), in the receipt's order.
///
/// # Errors
/// A data entry whose key is not a map key or whose value is not an entry.
pub fn nf_data_writes(receipt: &LedgerTransactionReceipt) -> Result<Vec<DataWrite>, ChangeError> {
    let mut out = Vec::new();
    for (resource, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
            continue;
        }
        let Some(entries) = partitions.get(&PartitionNumber(65)) else {
            continue;
        };
        for (key, change) in entries {
            let Some(new) = written(change) else { continue };
            let SubstateKey::Map(id) = key else {
                return Err(ChangeError::UndecodableId(*resource));
            };
            let payload =
                entry_payload(new).map_err(|NotAnEntry| ChangeError::UndecodableId(*resource))?;
            out.push((*resource, id.clone(), payload));
        }
    }
    Ok(out)
}

/// The schemas one transaction stored: (node, hash, the schema's SBOR), any node's schema
/// partition.
#[must_use]
pub fn schema_writes(receipt: &LedgerTransactionReceipt) -> Vec<(NodeId, SchemaHash, Vec<u8>)> {
    let mut out = Vec::new();
    for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        let Some(entries) = partitions.get(&PartitionNumber(SCHEMAS_PARTITION)) else {
            continue;
        };
        for (key, change) in entries {
            let (SubstateKey::Map(key), Some(new)) = (key, written(change)) else {
                continue;
            };
            let (Ok(hash), Some(schema)) = (scrypto_decode::<SchemaHash>(key), entry_value(new))
            else {
                continue;
            };
            out.push((*node, hash, schema));
        }
    }
    out
}

/// The types blueprint definitions name, from the packages one transaction wrote: (package,
/// blueprint, type name, its type).
#[must_use]
pub fn blueprint_type_writes(
    receipt: &LedgerTransactionReceipt,
) -> Vec<(NodeId, String, String, ScopedTypeId)> {
    let mut out = Vec::new();
    for (package, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if package.entity_type() != Some(EntityType::GlobalPackage) {
            continue;
        }
        let Some(entries) = partitions.get(&PartitionNumber(BLUEPRINT_DEFINITIONS_PARTITION))
        else {
            continue;
        };
        for (key, change) in entries {
            let (SubstateKey::Map(key), Some(new)) = (key, written(change)) else {
                continue;
            };
            let Ok(key) = scrypto_decode::<BlueprintVersionKey>(key) else {
                continue;
            };
            for (name, scoped) in blueprint_types(new) {
                out.push((*package, key.blueprint.clone(), name, scoped));
            }
        }
    }
    out
}

/// The id types of the non-fungible resources one transaction created.
#[must_use]
pub fn nf_id_type_writes(receipt: &LedgerTransactionReceipt) -> Vec<(NodeId, NonFungibleIdType)> {
    let mut out = Vec::new();
    for (resource, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
            continue;
        }
        let Some(change) = partitions
            .get(&PartitionNumber(64))
            .and_then(|fields| fields.get(&SubstateKey::Field(0)))
        else {
            continue;
        };
        if let Some(found) = written(change).and_then(|new| id_type(new)) {
            out.push((*resource, found));
        }
    }
    out
}

/// The key and value types of the key-value stores one transaction created.
#[must_use]
pub fn kv_type_writes(
    receipt: &LedgerTransactionReceipt,
) -> Vec<(NodeId, (GenericSubstitution, GenericSubstitution))> {
    let mut out = Vec::new();
    for (store, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if store.entity_type() != Some(EntityType::InternalKeyValueStore) {
            continue;
        }
        let Some(change) = partitions
            .get(&PartitionNumber(0))
            .and_then(|fields| fields.get(&SubstateKey::Field(0)))
        else {
            continue;
        };
        if let Some(found) = written(change).and_then(|new| kv_types(new)) {
            out.push((*store, found));
        }
    }
    out
}

/// The data types of the non-fungible resources one transaction created.
#[must_use]
pub fn nf_data_type_writes(
    receipt: &LedgerTransactionReceipt,
) -> Vec<(NodeId, GenericSubstitution)> {
    let mut out = Vec::new();
    for (resource, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if resource.entity_type() != Some(EntityType::GlobalNonFungibleResourceManager) {
            continue;
        }
        let Some(fields) = partitions.get(&PartitionNumber(0)) else {
            continue;
        };
        for change in fields.values() {
            if let Some(found) = written(change).and_then(|new| data_type(new)) {
                out.push((*resource, found));
            }
        }
    }
    out
}
