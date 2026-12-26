//! Facts about vaults, entities and entries read from single substates.
use super::*;

/// A key-value store's substate: its type, or one of its entries.
fn kv_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (store, partition, sort) = split_db_key(key)?;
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
    Ok(Some(VaultFact::Map(MapFact::Kv(KvEntry {
        store,
        key: key.to_vec(),
        sort: sort.to_vec(),
        value,
        locked,
    }))))
}

/// A locker's account-claims entry (an entry of another shape gives nothing).
fn locker_claim_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (locker, _, sort) = split_db_key(key)?;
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
    let (entity, _, sort) = split_db_key(key)?;
    let key = map_key(entity, sort)?;
    let (value, locked) = metadata_entry(value).map_err(|_| SeedError::BadIdKey(entity))?;
    Ok(Some(VaultFact::Map(MapFact::Metadata(KvEntry {
        store: entity,
        key: key.to_vec(),
        sort: sort.to_vec(),
        value,
        locked,
    }))))
}

/// An account's resource preference or authorized depositor.
fn account_rule_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (account, partition, sort) = split_db_key(key)?;
    let key = map_key(account, sort)?;
    let (value, locked) = metadata_entry(value).map_err(|_| SeedError::BadIdKey(account))?;
    Ok(Some(VaultFact::Map(MapFact::AccountRule {
        partition,
        entry: KvEntry {
            store: account,
            key: key.to_vec(),
            sort: sort.to_vec(),
            value,
            locked,
        },
    })))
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
    let (node, partition, sort) = split_db_key(key)?;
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
pub(super) fn map_key(node: NodeId, sort: &[u8]) -> Result<&[u8], SeedError> {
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
    let (node, _, sort) = split_db_key(key)?;
    let Ok(hash) = scrypto_decode::<SchemaHash>(map_key(node, sort)?) else {
        return Ok(None);
    };
    Ok(entry_value(value).map(|schema| {
        VaultFact::Schema(SchemaEntry {
            node,
            hash,
            sort: sort.to_vec(),
            schema,
        })
    }))
}

/// A package's blueprint definition: the types its interface names.
fn blueprint_fact(key: &[u8], value: &[u8]) -> Result<Option<VaultFact>, SeedError> {
    let (package, _, sort) = split_db_key(key)?;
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
