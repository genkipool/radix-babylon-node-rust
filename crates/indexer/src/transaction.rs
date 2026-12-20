//! The writes of one transaction: ids, locations, mints, key-value entries and data.

use super::*;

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
        let value = [parent.node.as_bytes(), &[parent.partition.0]].concat();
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
            version.to_be_bytes().to_vec(),
            [attos(fee), attos(tip)].concat(),
        );
    }
    let balance = |e| IndexError::Changes(version, ChangeError::Balance(e));
    let mut vaults = fungible_vault_changes(receipt).map_err(balance)?;
    vaults.extend(non_fungible_vault_changes(receipt).map_err(balance)?);
    let creation_order = vault_creation_order(receipt)
        .map_err(|e| IndexError::Changes(version, ChangeError::Balance(e)))?;
    for (vault, change) in vaults {
        match change.new {
            Some(amount) => {
                batch.put(
                    Table::VaultBalance,
                    vault.as_bytes().to_vec(),
                    vault_balance_value(attos(amount), version),
                );
                batch.put(
                    Table::VaultHistory,
                    vault_history_key(vault.as_bytes(), version),
                    attos(amount).to_vec(),
                );
                batch.put(
                    Table::HistoryByVersion,
                    [&version.to_be_bytes()[..], vault.as_bytes()].concat(),
                    Vec::new(),
                );
            }
            None => {
                batch.delete(Table::VaultBalance, vault.as_bytes().to_vec());
                batch.put(
                    Table::VaultHistory,
                    vault_history_key(vault.as_bytes(), version),
                    Vec::new(),
                );
                batch.put(
                    Table::HistoryByVersion,
                    [&version.to_be_bytes()[..], vault.as_bytes()].concat(),
                    Vec::new(),
                );
            }
        }
        if change.previous.is_none() {
            let owner = ancestry.global_root(&vault).ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownOwner(vault),
            ))?;
            let resource = ancestry.resource_of(&vault).ok_or(IndexError::Changes(
                version,
                ChangeError::UnknownResource(vault),
            ))?;
            batch.put(
                Table::EntityVault,
                [owner.as_bytes(), resource.as_bytes(), vault.as_bytes()].concat(),
                entity_vault_value(
                    version,
                    creation_order
                        .get(&vault)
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
    let mut touched: IndexSet<NodeId> = index_set_new();
    for c in entity_changes(receipt, ancestry).map_err(|e| IndexError::Changes(version, e))? {
        touched.insert(c.entity);
    }
    for c in non_fungible_changes(receipt, ancestry).map_err(|e| IndexError::Changes(version, e))? {
        touched.insert(c.entity);
    }
    for entity in touched {
        batch.put(Table::EntityTx, entity_tx_key(&entity, version), Vec::new());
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
        let key = [change.vault.as_bytes(), &change.key[..]].concat();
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
            [resource.as_bytes(), &change.key[..]].concat(),
            nf_location_value(version, Some(change.vault.as_bytes())),
        );
    }
    for (resource, key) in burned_ids(receipt).map_err(|e| IndexError::Changes(version, e))? {
        batch.put(
            Table::NfLocation,
            [resource.as_bytes(), &key[..]].concat(),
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
            [resource.as_bytes(), &key[..]].concat(),
            first_seen_value(version, place),
        );
        batch.put(
            Table::NfMintOrder,
            first_seen_order_key(resource.as_bytes(), version, place, &key),
            count.to_be_bytes().to_vec(),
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
) -> Result<Vec<KvWrite>, IndexError> {
    let mut deltas: Vec<(NodeId, i64)> = Vec::new();
    let mut place = 0u32;
    let writes = kv_writes(receipt).map_err(|e| IndexError::Changes(version, e))?;
    for write in &writes {
        let store_key = [write.store.as_bytes(), &write.key[..]].concat();
        batch.put(
            Table::KvEntry,
            [&store_key[..], &version.to_be_bytes()].concat(),
            kv_entry_value(write.value.as_deref(), write.locked),
        );
        if write.created && !entries.kv_key_known(&store_key, version)? {
            batch.put(
                Table::KvKey,
                store_key.clone(),
                first_seen_value(version, place),
            );
            batch.put(
                Table::KvKeyOrder,
                first_seen_order_key(write.store.as_bytes(), version, place, &write.key),
                Vec::new(),
            );
            entries.kv_keys.insert(store_key);
            place += 1;
        }
        if write.delta != 0 {
            match deltas.iter_mut().find(|(s, _)| *s == write.store) {
                Some((_, d)) => *d += i64::from(write.delta),
                None => deltas.push((write.store, i64::from(write.delta))),
            }
        }
    }
    for (kv, delta) in deltas {
        if delta == 0 {
            continue;
        }
        let before = entries.kv_count(&kv, version)?;
        let after = before
            .checked_add_signed(delta)
            .ok_or_else(|| IndexError::Store(version, format!("{kv:?}: count below zero")))?;
        entries.kv_counts.insert(kv, after);
        batch.put(
            Table::KvCount,
            [kv.as_bytes(), &version.to_be_bytes()[..]].concat(),
            after.to_be_bytes().to_vec(),
        );
    }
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
    for (node, hash, schema) in schema_writes(receipt) {
        batch.put(
            Table::Schema,
            [node.as_bytes(), &hash.0.0[..]].concat(),
            schema,
        );
    }
    for (package, blueprint, name, ScopedTypeId(hash, type_id)) in blueprint_type_writes(receipt) {
        batch.put(
            Table::BlueprintType,
            blueprint_type_key(package.as_bytes(), &blueprint, &name),
            [&hash.0.0[..], &scrypto_encode(&type_id).unwrap_or_default()].concat(),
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
