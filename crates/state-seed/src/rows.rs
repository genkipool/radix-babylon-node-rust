use std::collections::BTreeMap;
use std::time::Instant;

use radix_common::prelude::{NodeId, ScopedTypeId, scrypto_encode};
use radixd_index_store::{
    PLACE_UNKNOWN, Store, Table, blueprint_type_key, blueprint_type_value, first_seen_value,
    map_entry_key, nf_data_value, nf_entry_value, nf_location_value, nf_order_key, nf_order_value,
    node_entry_key, schema_row_key, substate_key, u64_value,
};
use radixd_ingest::vault_id_changes;

use crate::chunked::Chunked;
use crate::history::{fill_creation_order, write_history_base, write_mint_order};
use crate::mints::verify_mint_versions;
use crate::node_db::NodeDb;
use crate::report::verify_step;
use crate::rules::{
    DataEntry, ID_INDEX_PARTITION, NF_DATA_PARTITION, SeedError, VaultFact, creation_leaf,
    details_substate, global_entity, node_key,
};
use crate::verify_versions::{verify_balance_versions, verify_location_versions};
use crate::{
    SeedFailure, SeedLimits, SeedReport, UNKNOWN_ID_PLACE, VaultIds, blueprints_seed, codes_seed,
    decoded_receipt, kv_seed, lockers_seed, scan_threads, seed_markers, seed_totals,
    subintents_seed,
};

use crate::pending::Budget;

/// A global entity's row, when `key` is its `TypeInfo`: dated by that leaf (its creation).
fn global_row(
    node: &NodeDb,
    tip: u64,
    key: &[u8],
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    if let Some(entity) = global_entity(key)? {
        report.global_entities += 1;
        let created = node.upsert_version(tip, creation_leaf(&entity))?;
        out.push((
            Table::GlobalEntity,
            entity.as_bytes().to_vec(),
            u64_value(created),
        ))?;
    }
    Ok(())
}

/// The rows of a global entity's substates: its creation, and the substates details read.
pub(super) fn entity_rows(
    node: &NodeDb,
    tip: u64,
    substate: (&[u8], &[u8]),
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    global_row(node, tip, substate.0, out, report)?;
    details_row(node, tip, substate, out, report)
}

/// A substate entity details read, when `key` is one: as stored, at its leaf's version.
fn details_row(
    node: &NodeDb,
    tip: u64,
    (key, value): (&[u8], &[u8]),
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    if let Some((entity, partition, kept, sort)) = details_substate(key)? {
        report.details_substates += 1;
        let written = node.upsert_version(tip, (node_key(&entity), partition, sort))?;
        out.push((
            Table::Substate,
            substate_key(entity.as_bytes(), partition, &kept, written),
            value.to_vec(),
        ))?;
    }
    Ok(())
}

/// The passes over the written tables: versions checked against the receipts, then the rows
/// derived from them (mint order, history base, vault creation order).
pub(super) fn check_and_derive(
    node: &NodeDb,
    store: &Store,
    limits: SeedLimits,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let started = Instant::now();
    let SeedLimits {
        rewrite: rewrite_scan,
        first_sighting,
        threads,
        pending_budget,
        markers,
    } = limits;
    verify_step(report, "balance versions", |r| {
        let budget = Budget::new(pending_budget);
        verify_balance_versions(node, store, rewrite_scan, &budget, r)
    })?;
    verify_step(report, "location versions", |r| {
        let budget = Budget::new(pending_budget);
        verify_location_versions(node, store, rewrite_scan, &budget, r)
    })?;
    verify_step(report, "mint and data versions", |r| {
        let budget = Budget::new(pending_budget);
        verify_mint_versions(node, store, rewrite_scan, &budget, r)
    })?;
    verify_step(report, "key-value versions", |r| {
        let budget = Budget::new(pending_budget);
        let scan = (first_sighting, scan_threads(threads));
        kv_seed::verify_versions(node, store, scan, &budget, r)
    })?;
    verify_step(report, "lockers", |r| lockers_seed::write_lockers(store, r))?;
    verify_step(report, "blueprint order", |r| {
        blueprints_seed::write_blueprint_touches(node, store, r)
    })?;
    verify_step(report, "code order", |r| {
        codes_seed::write_code_touches(node, store, r)
    })?;
    verify_step(report, "mint order", |_| write_mint_order(store))?;
    verify_step(report, "history base", |_| write_history_base(store))?;
    verify_step(report, "subintents", |r| {
        subintents_seed::write_subintents(node, store, r)
    })?;
    verify_step(report, "receipt totals", |r| {
        r.totals = seed_totals(node, store, r.tip, scan_threads(threads))?;
        Ok(())
    })?;
    verify_step(report, "transaction markers", |r| {
        r.markers = seed_markers(node, store, (r.tip, markers), scan_threads(threads))?;
        Ok(())
    })?;
    report.verify_time = started.elapsed();

    let started = Instant::now();
    fill_creation_order(node, store, report)?;
    report.creation_order_time = started.elapsed();
    Ok(())
}

/// An id's entry in its resource's data: its `nf_mint` row, at the leaf's version (the mint's,
/// unless the entry was written since: a data update, a burn; checked against the receipts
/// later), pushed here; and for a burned id its `nf_location` row, given back.
/// The rows of a schema, of a blueprint's named types, or of a resource's data type.
pub(super) fn type_rows(
    fact: VaultFact,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let row = match fact {
        VaultFact::Schema { node, hash, schema } => {
            report.schemas += 1;
            (
                Table::Schema,
                schema_row_key(node.as_bytes(), &hash.0.0),
                schema,
            )
        }
        VaultFact::BlueprintTypes {
            package,
            blueprint,
            types,
        } => {
            for (name, ScopedTypeId(hash, type_id)) in types {
                report.blueprint_types += 1;
                out.push((
                    Table::BlueprintType,
                    blueprint_type_key(package.as_bytes(), &blueprint, &name),
                    blueprint_type_value(&hash.0.0, &scrypto_encode(&type_id).unwrap_or_default()),
                ))?;
            }
            return Ok(());
        }
        VaultFact::DataType {
            resource,
            data_type,
        } => {
            report.nf_data_types += 1;
            (
                Table::NfDataType,
                resource.as_bytes().to_vec(),
                scrypto_encode(&data_type).unwrap_or_default(),
            )
        }
        VaultFact::IdType { resource, id_type } => (
            Table::NfIdType,
            resource.as_bytes().to_vec(),
            scrypto_encode(&id_type).unwrap_or_default(),
        ),
        VaultFact::KvType { store, types } => {
            report.kv_types += 1;
            (
                Table::KvType,
                store.as_bytes().to_vec(),
                scrypto_encode(&types).unwrap_or_default(),
            )
        }
        _ => return Ok(()),
    };
    out.push(row)?;
    Ok(())
}

pub(super) fn data_rows(
    node: &NodeDb,
    tip: u64,
    DataEntry {
        resource,
        id,
        sort,
        burned,
        payload,
    }: DataEntry,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let leaf = node.upsert_version(tip, (node_key(&resource), NF_DATA_PARTITION, sort))?;
    let key = node_entry_key(resource.as_bytes(), &id);
    // The data as it stands, at its leaf's version until the mint check dates its last real
    // write; earlier values are not in the node's state.
    out.push((
        Table::NfData,
        map_entry_key(resource.as_bytes(), &id, leaf),
        nf_data_value(payload.as_deref()),
    ))?;
    report.nf_minted += 1;
    out.push((
        Table::NfMint,
        key.clone(),
        first_seen_value(leaf, PLACE_UNKNOWN),
    ))?;
    if burned {
        report.nf_burned += 1;
        out.push((Table::NfLocation, key, nf_location_value(leaf, None)))?;
    }
    Ok(())
}

/// Writes one vault's ids, each first seen at its leaf's version; ids sharing a version are
/// ordered as that receipt lists them entering the vault.
/// Adds an id to the vault being gathered; when it is another vault's, starts that vault and
/// gives back the finished one.
pub(super) fn gather_id(
    ids: &mut Option<VaultIds>,
    last_resource: Option<(NodeId, NodeId)>,
    vault: NodeId,
    id: (Vec<u8>, Vec<u8>),
) -> Option<VaultIds> {
    match ids {
        Some((current, _, held)) if *current == vault => {
            held.push(id);
            None
        }
        _ => {
            let resource = last_resource.and_then(|(v, r)| (v == vault).then_some(r));
            ids.replace((vault, resource, vec![id]))
        }
    }
}

pub(super) fn write_vault_ids(
    node: &NodeDb,
    tip: u64,
    (vault, resource, held): VaultIds,
    out: &mut Chunked<'_>,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let key = node_key(&vault);
    let mut by_version: BTreeMap<u64, Vec<Vec<u8>>> = BTreeMap::new();
    for (id, sort) in held {
        let version = node.upsert_version(tip, (key.clone(), ID_INDEX_PARTITION, sort))?;
        by_version.entry(version).or_default().push(id);
    }
    for (version, mut group) in by_version {
        let placed: Vec<(Vec<u8>, u32)> = if group.len() == 1 {
            group.into_iter().map(|id| (id, 0)).collect()
        } else {
            match id_order(node, version, &vault)? {
                Some(order) if group.iter().all(|id| order.contains_key(id)) => {
                    report.nf_id_ties_ordered += group.len() as u64;
                    group
                        .into_iter()
                        .map(|id| {
                            let place = order.get(&id).copied().unwrap_or(UNKNOWN_ID_PLACE);
                            (id, place)
                        })
                        .collect()
                }
                _ => {
                    report.nf_id_ties_unknown += group.len() as u64;
                    group.sort();
                    (UNKNOWN_ID_PLACE..)
                        .zip(group)
                        .map(|(p, id)| (id, p))
                        .collect()
                }
            }
        };
        for (id, place) in placed {
            report.nf_ids += 1;
            out.push((
                Table::NfEntry,
                node_entry_key(vault.as_bytes(), &id),
                nf_entry_value(version, place, true),
            ))?;
            out.push((
                Table::NfOrder,
                nf_order_key(vault.as_bytes(), version, place),
                nf_order_value(true, &id),
            ))?;
            match resource {
                Some(resource) => out.push((
                    Table::NfLocation,
                    node_entry_key(resource.as_bytes(), &id),
                    nf_location_value(version, Some(vault.as_bytes())),
                ))?,
                None => report.nf_ids_without_resource += 1,
            }
        }
    }
    Ok(())
}

/// The ids entering `vault` at `version`, each with its place in the receipt's order; `None`
/// when the receipt is pruned.
fn id_order(
    node: &NodeDb,
    version: u64,
    vault: &NodeId,
) -> Result<Option<std::collections::HashMap<Vec<u8>, u32>>, SeedFailure> {
    let Some(receipt) = decoded_receipt(node, version)? else {
        return Ok(None);
    };
    let changes = vault_id_changes(&receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    Ok(Some(
        (0u32..)
            .zip(changes.into_iter().filter(|c| c.deposited))
            .filter(|(_, c)| c.vault == *vault)
            .map(|(place, c)| (c.key, place))
            .collect(),
    ))
}
