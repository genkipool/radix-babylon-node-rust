//! Who holds each resource, from the vaults the seed has written: the follower's `holding` and
//! `holder_order` rows, as if it had read every transaction. A holder's amount is the sum of its
//! vaults, and its date the last one of theirs, so the vaults' own dates must be right by now.

use std::collections::{BTreeMap, HashMap};

use radix_common::math::{CheckedAdd, Decimal, I192};
use radix_common::prelude::NodeId;
use radixd_index_store::{
    HOLDERS_KNOWN, Holding, Rows, Store, Table, decode_u64_value, decode_vault_balance,
    holder_order_key, holding_key, holding_value, u64_value,
};
use radixd_indexer::{RowError, stored_parent};
use radixd_ingest::owner_above;

use crate::SeedFailure;
use crate::chunked::{Chunked, pieces};
use crate::rules::SeedError;

/// What one global entity's vaults of one resource hold: for itself, and for each internal
/// component that owns some of them.
struct Held {
    global: NodeId,
    resource: NodeId,
    sums: BTreeMap<NodeId, (Decimal, u64)>,
}

/// Writes every holder's rows from `entity_vault`, `vault_balance`, `parent` and `global_entity`,
/// and last the [`HOLDERS_KNOWN`] mark. How many holdings there are.
///
/// # Errors
/// The store's; [`SeedError::Holder`] for a vault whose rows do not tell what it holds and for
/// whom.
pub fn seed_holders(store: &Store) -> Result<u64, SeedFailure> {
    let mut out = Chunked::new(store);
    let mut counts: HashMap<NodeId, u64> = HashMap::new();
    let mut holdings = 0;
    let mut run: Option<Held> = None;
    // A global entity's vaults come together, and in them each resource's.
    for piece in pieces(store, Table::EntityVault) {
        for (key, _) in piece? {
            let [global, resource, vault] = three_nodes(&key)?;
            let held = match &mut run {
                Some(held) if held.global == global && held.resource == resource => held,
                _ => {
                    if let Some(done) = run.take() {
                        holdings += write_held(store, &done, &mut counts, &mut out)?;
                    }
                    run.insert(Held {
                        global,
                        resource,
                        sums: BTreeMap::new(),
                    })
                }
            };
            add_vault(store, held, &vault)?;
        }
    }
    if let Some(done) = run {
        holdings += write_held(store, &done, &mut counts, &mut out)?;
    }
    for (resource, count) in counts {
        let key = resource.as_bytes().to_vec();
        out.push((Table::HolderOrder, key, u64_value(count)))?;
    }
    out.flush()?;
    // The mark last: a seed cut short before it answers no request about holders.
    out.push((Table::Checkpoint, HOLDERS_KNOWN.to_vec(), Vec::new()))?;
    out.flush()?;
    Ok(holdings)
}

/// The global entity, resource and vault of an `entity_vault` key.
fn three_nodes(key: &[u8]) -> Result<[NodeId; 3], SeedError> {
    let bad = || SeedError::BadSubstateKey(key.to_vec());
    let (nodes, []) = key.as_chunks::<{ NodeId::LENGTH }>() else {
        return Err(bad());
    };
    let nodes: [_; 3] = nodes.try_into().map_err(|_| bad())?;
    Ok(nodes.map(NodeId))
}

/// Adds what `vault` holds to its owners' sums, unless it is one of royalties.
fn add_vault(store: &Store, held: &mut Held, vault: &NodeId) -> Result<(), SeedFailure> {
    let bad = || SeedFailure::Rule(SeedError::Holder(*vault));
    let above = |node: &NodeId| {
        stored_parent(store, node).map_err(|e| match e {
            RowError::Store(e) => SeedFailure::Store(e),
            RowError::Malformed => bad(),
        })
    };
    let parent = above(vault)?.ok_or_else(bad)?;
    if parent.keeps_royalties() {
        return Ok(());
    }
    let owner = owner_above(parent, above)?.ok_or_else(bad)?;
    let row = store.lookup(Table::VaultBalance, vault.as_bytes())?;
    let (attos, updated) = row
        .and_then(|row| decode_vault_balance(&row))
        .ok_or_else(bad)?;
    let amount = Decimal::from_attos(I192::from_le_bytes(&attos));
    let inner = (owner != held.global).then_some(owner);
    for holder in [Some(held.global), inner].into_iter().flatten() {
        let (sum, last) = held.sums.entry(holder).or_insert((Decimal::ZERO, updated));
        *sum = sum.checked_add(amount).ok_or_else(bad)?;
        *last = updated.max(*last);
    }
    Ok(())
}

/// Writes the rows of the holders that have something, and counts them.
fn write_held(
    store: &Store,
    held: &Held,
    counts: &mut HashMap<NodeId, u64>,
    out: &mut Chunked<'_>,
) -> Result<u64, SeedFailure> {
    let holders = held.sums.iter().filter(|(_, (sum, _))| !sum.is_zero());
    let mut written = 0;
    let mut created = None;
    for (holder, (sum, updated)) in holders {
        let created = match created {
            Some(created) => created,
            None => *created.insert(creation(store, &held.global)?),
        };
        let holding = Holding {
            attos: sum.attos().to_le_bytes(),
            updated: *updated,
            created,
        };
        let (holder, resource) = (holder.as_bytes(), held.resource.as_bytes());
        out.push((
            Table::Holding,
            holding_key(holder, resource),
            holding_value(&holding),
        ))?;
        out.push((
            Table::HolderOrder,
            holder_order_key(resource, holding.attos, created, holder),
            u64_value(*updated),
        ))?;
        written += 1;
    }
    if written > 0 {
        *counts.entry(held.resource).or_default() += written;
    }
    Ok(written)
}

/// The version a global entity was created at; 0 when the index does not know it, as the
/// follower has it.
fn creation(store: &Store, global: &NodeId) -> Result<u64, SeedFailure> {
    let row = store.lookup(Table::GlobalEntity, global.as_bytes())?;
    row.map_or(Ok(0), |row| {
        decode_u64_value(&row).ok_or(SeedFailure::Rule(SeedError::Holder(*global)))
    })
}

#[cfg(test)]
#[path = "holders_seed_tests.rs"]
mod tests;
