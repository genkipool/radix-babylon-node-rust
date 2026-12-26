//! Who holds each resource, as the Gateway's `EntityResourceProcessor` keeps `resource_holders`:
//! the sum of a holder's vaults, for the global entity they are in and for the internal component
//! that owns them.

use radixd_index_store::{
    Holding, Rows, decode_holding, holder_order_key, holding_key, holding_value,
};
use radixd_ingest::VaultChange;

use super::*;

/// What a stretch learned of holders.
#[derive(Default)]
pub(super) struct Holders {
    /// What each holder ‖ resource has after it so far.
    held: HashMap<Vec<u8>, Option<Holding>>,
    /// How many hold each resource after it so far.
    counts: HashMap<NodeId, u64>,
    /// The global entities it created.
    created: HashMap<NodeId, u64>,
}

impl Holders {
    /// That a transaction created `entity`.
    pub(super) fn created(&mut self, entity: NodeId, version: u64) {
        self.created.insert(entity, version);
    }
}

fn malformed(version: u64, table: Table) -> IndexError {
    IndexError::Store(version, format!("malformed {table:?} row"))
}

impl StretchState<'_> {
    /// What a holder had of a resource before the next change.
    fn held(&self, key: &[u8], version: u64) -> Result<Option<Holding>, IndexError> {
        if let Some(held) = self.holders.held.get(key) {
            return Ok(*held);
        }
        let row = self.store.lookup(Table::Holding, key);
        row.map_err(bad(version))?
            .map(|row| decode_holding(&row).ok_or_else(|| malformed(version, Table::Holding)))
            .transpose()
    }

    /// A number under a node: `counted` in this stretch, or `table`'s (0 for none).
    fn number(
        &self,
        counted: &HashMap<NodeId, u64>,
        (table, node): (Table, &NodeId),
        version: u64,
    ) -> Result<u64, IndexError> {
        if let Some(number) = counted.get(node) {
            return Ok(*number);
        }
        let row = self.store.lookup(table, node.as_bytes());
        row.map_err(bad(version))?.map_or(Ok(0), |row| {
            decode_u64_value(&row).ok_or_else(|| malformed(version, table))
        })
    }
}

/// The holders whose vaults one transaction wrote (none unless the index holds them all).
pub(super) fn index_holders(
    batch: &mut Batch,
    (version, vaults): (u64, &IndexMap<NodeId, VaultChange>),
    ancestry: &Ancestry,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    if !entries.holders_known {
        return Ok(());
    }
    let unknown = |e| IndexError::Changes(version, e);
    // Each pair once, whatever vaults of it were written.
    let mut changes: IndexMap<(NodeId, NodeId), (NodeId, Decimal)> = index_map_new();
    for (vault, change) in vaults {
        // An empty vault dropped changes nothing, not even the date: the Gateway does not look at it.
        let dropped = change.new.is_none() && change.previous.is_none_or(|had| had.is_zero());
        if dropped || ancestry.is_royalty_vault(vault) {
            continue;
        }
        let no_owner = || unknown(ChangeError::UnknownOwner(*vault));
        let global = ancestry.global_root(vault).ok_or_else(no_owner)?;
        let owner = ancestry.owner(vault).ok_or_else(no_owner)?;
        let resource = ancestry
            .resource_of(vault)
            .ok_or_else(|| unknown(ChangeError::UnknownResource(*vault)))?;
        let delta = change
            .delta(vault)
            .map_err(|e| unknown(ChangeError::Balance(e)))?;
        for holder in [Some(global), (owner != global).then_some(owner)] {
            let Some(holder) = holder else { continue };
            let (_, sum) = changes
                .entry((holder, resource))
                .or_insert((global, Decimal::ZERO));
            *sum = sum
                .checked_add(delta)
                .ok_or(IndexError::Holding(version, holder))?;
        }
    }
    for ((holder, resource), (global, delta)) in changes {
        hold(
            batch,
            version,
            (&holder, &resource),
            (&global, delta),
            entries,
        )?;
    }
    Ok(())
}

/// One holder's new amount of a resource: its row, its place among the holders and their count.
fn hold(
    batch: &mut Batch,
    version: u64,
    (holder, resource): (&NodeId, &NodeId),
    (global, delta): (&NodeId, Decimal),
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    let key = holding_key(holder.as_bytes(), resource.as_bytes());
    let before = entries.held(&key, version)?;
    let had = before.map_or(Decimal::ZERO, |held| {
        Decimal::from_attos(I192::from_le_bytes(&held.attos))
    });
    let has = had
        .checked_add(delta)
        .filter(|has| !has.is_negative())
        .ok_or(IndexError::Holding(version, *holder))?;
    let place = |held: &Holding| {
        let resource = resource.as_bytes();
        holder_order_key(resource, held.attos, held.created, holder.as_bytes())
    };
    let after = if has.is_zero() {
        None
    } else {
        let created = match before {
            Some(held) => held.created,
            // One the index did not see created is as old as any: only the order of ties.
            None => {
                let created = &entries.holders.created;
                entries.number(created, (Table::GlobalEntity, global), version)?
            }
        };
        Some(Holding {
            attos: attos(has),
            updated: version,
            created,
        })
    };
    if let Some(held) = &before
        && after.is_none_or(|now| now.attos != held.attos)
    {
        batch.delete(Table::HolderOrder, place(held));
    }
    match &after {
        Some(held) => {
            batch.put(Table::Holding, key.clone(), holding_value(held));
            batch.put(Table::HolderOrder, place(held), u64_value(version));
        }
        None if before.is_some() => batch.delete(Table::Holding, key.clone()),
        None => {}
    }
    if before.is_some() != after.is_some() {
        let counts = &entries.holders.counts;
        let count = entries.number(counts, (Table::HolderOrder, resource), version)?;
        let count = if after.is_some() {
            count.checked_add(1)
        } else {
            count.checked_sub(1)
        }
        .ok_or_else(|| malformed(version, Table::HolderOrder))?;
        batch.put(
            Table::HolderOrder,
            resource.as_bytes().to_vec(),
            u64_value(count),
        );
        entries.holders.counts.insert(*resource, count);
    }
    entries.holders.held.insert(key, after);
    Ok(())
}

#[cfg(test)]
#[path = "holders_tests.rs"]
mod tests;
