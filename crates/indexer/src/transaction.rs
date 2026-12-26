//! The writes of one transaction: ids, locations, mints, key-value entries and data.

use super::*;
use crate::maps::{KeyRule, index_map_writes};

/// The writes of one transaction.
pub(super) fn index_one(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    ancestry: &mut Ancestry,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    let learned = ancestry
        .learn_from(receipt)
        .map_err(|e| IndexError::Ancestry(version, e))?;
    for (child, parent) in learned.parents {
        let value = parent_value(parent.node.as_bytes(), parent.partition.0);
        batch.put(Table::Parent, child.as_bytes().to_vec(), value);
    }
    for (vault, resource) in learned.resources {
        batch.put(
            Table::VaultResource,
            vault.as_bytes().to_vec(),
            resource.as_bytes().to_vec(),
        );
    }
    let fee = fee_paid(receipt).map_err(|e| IndexError::Fee(version, e))?;
    if !fee.is_zero() {
        let tip = tip_paid(receipt).map_err(|e| IndexError::Fee(version, e))?;
        batch.put(
            Table::TxFee,
            version_key(version),
            tx_fee_value(attos(fee), attos(tip)),
        );
    }
    let balance = |e| IndexError::Changes(version, ChangeError::Balance(e));
    let mut vaults = fungible_vault_changes(receipt).map_err(balance)?;
    vaults.extend(non_fungible_vault_changes(receipt).map_err(balance)?);
    let creation_order = vault_creation_order(receipt)
        .map_err(|e| IndexError::Changes(version, ChangeError::Balance(e)))?;
    for (vault, change) in &vaults {
        match change.new {
            Some(amount) => {
                batch.put(
                    Table::VaultBalance,
                    vault.as_bytes().to_vec(),
                    vault_balance_value(attos(amount), version),
                );
                batch.put(
                    Table::VaultHistory,
                    versioned_key(vault.as_bytes(), version),
                    attos(amount).to_vec(),
                );
                batch.put(
                    Table::HistoryByVersion,
                    history_by_version_key(version, vault.as_bytes()),
                    Vec::new(),
                );
            }
            None => {
                batch.delete(Table::VaultBalance, vault.as_bytes().to_vec());
                batch.put(
                    Table::VaultHistory,
                    versioned_key(vault.as_bytes(), version),
                    Vec::new(),
                );
                batch.put(
                    Table::HistoryByVersion,
                    history_by_version_key(version, vault.as_bytes()),
                    Vec::new(),
                );
            }
        }
        if change.previous.is_none() {
            let owner = ancestry.global_root(vault).ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownOwner(*vault),
            ))?;
            let resource = ancestry.resource_of(vault).ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownResource(*vault),
            ))?;
            batch.put(
                Table::EntityVault,
                entity_vault_key(owner.as_bytes(), resource.as_bytes(), vault.as_bytes()),
                entity_vault_value(
                    version,
                    creation_order
                        .get(vault)
                        .copied()
                        .unwrap_or(CREATION_ORDER_UNKNOWN),
                ),
            );
        }
    }
    index_vault_ids(batch, version, receipt, entries)?;
    index_locations(batch, version, receipt, ancestry)?;
    index_mints(batch, version, receipt, entries)?;
    index_data(batch, version, receipt)?;
    let kv = index_kv(batch, version, receipt, entries)?;
    lockers::index_lockers(
        batch,
        (version, receipt),
        &kv,
        entries.store,
        &mut entries.lockers,
    )?;
    metadata::index_metadata(batch, version, receipt, entries)?;
    substates::index_substates(batch, version, receipt)?;
    account_rules::index_account_rules(batch, version, receipt)?;
    super::supply::index_supply(batch, version, receipt, entries)?;
    super::uptime::index_uptime(batch, version, receipt, entries)?;
    super::role_badges::index_role_badges(batch, version, receipt, entries)?;
    super::holders::index_holders(batch, (version, &vaults), ancestry, entries)?;
    let mut touched: IndexSet<NodeId> = index_set_new();
    let changes = |e| IndexError::Changes(version, e);
    let fungible = entity_changes(receipt, ancestry).map_err(changes)?;
    let non_fungible = non_fungible_changes(receipt, ancestry).map_err(changes)?;
    touched.extend(fungible.iter().map(|c| c.entity));
    touched.extend(non_fungible.iter().map(|c| c.entity));
    for entity in touched {
        batch.put(Table::EntityTx, entity_tx_key(&entity, version), Vec::new());
    }
    let markers = receipt_markers(receipt, &fungible, &non_fungible, ancestry).map_err(changes)?;
    for marker in markers {
        batch.put(Table::TxMarker, marker_key(marker, version), Vec::new());
    }
    Ok(())
}

/// The ids that entered and left non-fungible vaults: an id first seen in a vault gets its
/// place, kept for good; every change sets whether the vault holds it.
fn index_vault_ids(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    let mut next_place = 0u32;
    for change in vault_id_changes(receipt).map_err(|e| IndexError::Changes(version, e))? {
        let key = node_entry_key(change.vault.as_bytes(), &change.key);
        let (first_seen, place) = match entries.get(&key, version)? {
            Some((first_seen, place, _)) => (first_seen, place),
            None => {
                let place = next_place;
                next_place = next_place.saturating_add(1);
                (version, place)
            }
        };
        batch.put(
            Table::NfEntry,
            key.clone(),
            nf_entry_value(first_seen, place, change.deposited),
        );
        batch.put(
            Table::NfOrder,
            nf_order_key(change.vault.as_bytes(), first_seen, place),
            nf_order_value(change.deposited, &change.key),
        );
        entries
            .written
            .insert(key, (first_seen, place, change.deposited));
    }
    Ok(())
}

/// Where each id went: the vault it entered (its resource the vault's), or burned. A burn
/// comes after the deposits of the same transaction, so it wins.
fn index_locations(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    ancestry: &Ancestry,
) -> Result<(), IndexError> {
    for change in vault_id_changes(receipt).map_err(|e| IndexError::Changes(version, e))? {
        if !change.deposited {
            continue;
        }
        let resource = ancestry
            .resource_of(&change.vault)
            .ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownResource(change.vault),
            ))?;
        batch.put(
            Table::NfLocation,
            node_entry_key(resource.as_bytes(), &change.key),
            nf_location_value(version, Some(change.vault.as_bytes())),
        );
    }
    for (resource, key) in burned_ids(receipt).map_err(|e| IndexError::Changes(version, e))? {
        batch.put(
            Table::NfLocation,
            node_entry_key(resource.as_bytes(), &key),
            nf_location_value(version, None),
        );
    }
    Ok(())
}

/// The ids minted, each with its place among this transaction's mints (the receipt's order)
/// and its resource's count of minted ids with it.
fn index_mints(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    let minted = minted_ids(receipt).map_err(|e| IndexError::Changes(version, e))?;
    for (place, (resource, key)) in (0u32..).zip(minted) {
        let count = entries.minted(&resource, version)? + 1;
        entries.minted.insert(resource, count);
        batch.put(
            Table::NfMint,
            node_entry_key(resource.as_bytes(), &key),
            first_seen_value(version, place),
        );
        batch.put(
            Table::NfMintOrder,
            first_seen_order_key(resource.as_bytes(), version, place, &key),
            u64_value(count),
        );
    }
    Ok(())
}

/// Each key-value store write: the entry's new state, a key's first sighting and place, the
/// store's count of entries holding a value when it changes, and new stores' types.
fn index_kv(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut StretchState<'_>,
) -> Result<Vec<MapWrite>, IndexError> {
    let writes = kv_writes(receipt).map_err(|e| IndexError::Changes(version, e))?;
    index_map_writes(batch, version, KeyRule::Kv, &writes, entries)?;
    for (kv, types) in kv_type_writes(receipt) {
        batch.put(
            Table::KvType,
            kv.as_bytes().to_vec(),
            scrypto_encode(&types).unwrap_or_default(),
        );
    }
    Ok(writes)
}

/// Each id's data as written, and the schemas, blueprint types and resource data types that
/// let it be read as the Gateway writes it.
fn index_data(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
) -> Result<(), IndexError> {
    for (resource, id, payload) in
        nf_data_writes(receipt).map_err(|e| IndexError::Changes(version, e))?
    {
        batch.put(
            Table::NfData,
            map_entry_key(resource.as_bytes(), &id, version),
            nf_data_value(payload.as_deref()),
        );
    }
    let mut places: BTreeMap<NodeId, u32> = BTreeMap::new();
    for (node, hash, schema) in schema_writes(receipt) {
        let place = places.entry(node).or_default();
        batch.put(
            Table::SchemaOrder,
            first_seen_order_key(node.as_bytes(), version, *place, &hash.0.0),
            Vec::new(),
        );
        *place += 1;
        batch.put(
            Table::Schema,
            schema_row_key(node.as_bytes(), &hash.0.0),
            schema,
        );
    }
    for (package, blueprint, name, ScopedTypeId(hash, type_id)) in blueprint_type_writes(receipt) {
        batch.put(
            Table::BlueprintType,
            blueprint_type_key(package.as_bytes(), &blueprint, &name),
            blueprint_type_value(&hash.0.0, &scrypto_encode(&type_id).unwrap_or_default()),
        );
    }
    for (resource, id_type) in nf_id_type_writes(receipt) {
        batch.put(
            Table::NfIdType,
            resource.as_bytes().to_vec(),
            scrypto_encode(&id_type).unwrap_or_default(),
        );
    }
    for (resource, data_type) in nf_data_type_writes(receipt) {
        batch.put(
            Table::NfDataType,
            resource.as_bytes().to_vec(),
            scrypto_encode(&data_type).unwrap_or_default(),
        );
    }
    Ok(())
}
