//! The order of each package's blueprints in the seed. The Gateway lists a package's blueprints
//! by their last write, newest first, and within one transaction backwards from the order its
//! receipt first names them (see `radixd_ingest::blueprint_touches`). The substates pass dates
//! each blueprint's definition, dependencies, royalty config and auth template by its leaf;
//! this pass takes each blueprint's newest of those dates and reads that version's receipt for
//! the places. Earlier writes are not in the node's state.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use radix_common::prelude::{EntityType, NodeId};
use radixd_index_store::{Rows, Store, Table, decode_substate_key, package_touch_key};
use radixd_ingest::{MAIN_FIELDS_PARTITION, PACKAGE_AUTH_TEMPLATE_PARTITION, blueprint_touches};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::SeedRow;
use crate::{SeedFailure, SeedReport, decoded_receipt};

/// A package's keys (SBOR) grouped by the version that last wrote them.
pub(crate) type ByVersion = BTreeMap<u64, Vec<Vec<u8>>>;

/// Each package's map keys in `partitions` (a blueprint's `BlueprintVersionKey`, a code's
/// `CodeHash`, as SBOR) by the newest version that wrote any of their substates there, read
/// from the `substate` rows (node ‖ partition ‖ key ‖ version).
///
/// # Errors
/// The store's.
pub(crate) fn last_writes(
    store: &Store,
    partitions: RangeInclusive<u8>,
) -> Result<BTreeMap<NodeId, ByVersion>, SeedFailure> {
    let mut newest: BTreeMap<(NodeId, Vec<u8>), u64> = BTreeMap::new();
    let prefix = [EntityType::GlobalPackage as u8];
    for (row, _) in store.scan_prefix(Table::Substate, &prefix)? {
        let Some((node, partition, key, version)) = decode_substate_key(&row) else {
            continue;
        };
        if !partitions.contains(&partition) {
            continue;
        }
        let slot = newest.entry((NodeId(node), key.to_vec())).or_default();
        *slot = (*slot).max(version);
    }
    let mut out: BTreeMap<NodeId, ByVersion> = BTreeMap::new();
    for ((node, key), version) in newest {
        out.entry(node)
            .or_default()
            .entry(version)
            .or_default()
            .push(key);
    }
    Ok(out)
}

/// What the rows of one package's writes at one version came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dated {
    /// The receipt named every blueprint dated there.
    Confirmed,
    /// The receipt did not name `n` of them (a leaf rewritten with no write in the receipt):
    /// those follow the receipt's, in key order.
    Unconfirmed(u64),
    /// No receipt (pruned): all in key order.
    Unverifiable,
}

impl Dated {
    /// Adds one version's dating to the report's three counts of it.
    fn count(self, confirmed: &mut u64, unconfirmed: &mut u64, unverifiable: &mut u64) {
        match self {
            Self::Confirmed => *confirmed += 1,
            Self::Unconfirmed(n) => *unconfirmed += n,
            Self::Unverifiable => *unverifiable += 1,
        }
    }
}

/// The report's counts of one package touch table: rows, versions confirmed by their receipt,
/// keys their receipt does not name, versions without a receipt.
pub(crate) type TouchCounts<'a> = [&'a mut u64; 4];

/// How a table's rows are made: package, version, keys last written then, that version's receipt.
pub(crate) type TouchRows<K> =
    fn(&NodeId, u64, &[K], Option<&LedgerTransactionReceipt>) -> (Vec<SeedRow>, Dated);

/// Writes the rows of `written`, the keys of `package` last written at `version`, as
/// `touch_rows` makes them from that version's receipt, and counts them.
pub(crate) fn push_touches<K>(
    node: &NodeDb,
    out: &mut Chunked<'_>,
    (package, version, written): (&NodeId, u64, &[K]),
    touch_rows: TouchRows<K>,
    [touches, confirmed, unconfirmed, unverifiable]: TouchCounts<'_>,
) -> Result<(), SeedFailure> {
    let receipt = decoded_receipt(node, version)?;
    let (rows, dated) = touch_rows(package, version, written, receipt.as_ref());
    dated.count(confirmed, unconfirmed, unverifiable);
    *touches += rows.len() as u64;
    for row in rows {
        out.push(row)?;
    }
    Ok(())
}

/// The items a package's rows of one version name, in place order: every one its receipt names
/// for the package (`named`; `None` without a receipt), in the receipt's order, then those of
/// `written` (key order) it does not.
pub(crate) fn dated_items<K: PartialEq + Clone>(
    named: Option<Vec<K>>,
    written: &[K],
) -> (Vec<K>, Dated) {
    let receipt_kept = named.is_some();
    let mut items = named.unwrap_or_default();
    let missing: Vec<K> = written
        .iter()
        .filter(|k| !items.contains(k))
        .cloned()
        .collect();
    let dated = match (receipt_kept, missing.len() as u64) {
        (false, _) => Dated::Unverifiable,
        (true, 0) => Dated::Confirmed,
        (true, n) => Dated::Unconfirmed(n),
    };
    items.extend(missing);
    (items, dated)
}

/// The rows of `package` at `version` in one of the package touch tables: `values` in place
/// order.
pub(crate) fn rows_in_order(
    table: Table,
    package: &NodeId,
    version: u64,
    values: impl IntoIterator<Item = Vec<u8>>,
) -> Vec<SeedRow> {
    (0u32..)
        .zip(values)
        .map(|(place, value)| {
            let key = package_touch_key(package.as_bytes(), version, place);
            (table, key, value)
        })
        .collect()
}

/// The touch rows of `package`'s blueprints `keys` (key order), last written at `version`,
/// with that version's receipt when the node keeps it (see [`dated_items`]).
#[must_use]
pub(crate) fn touch_rows(
    package: &NodeId,
    version: u64,
    keys: &[Vec<u8>],
    receipt: Option<&LedgerTransactionReceipt>,
) -> (Vec<SeedRow>, Dated) {
    let named = receipt.map(|r| {
        let of_package = blueprint_touches(r).into_iter().find(|(n, _)| n == package);
        of_package.map(|(_, keys)| keys).unwrap_or_default()
    });
    let (items, dated) = dated_items(named, keys);
    let table = Table::PackageBlueprintTouch;
    (rows_in_order(table, package, version, items), dated)
}

/// Writes every package's blueprint touches (see the module's notes).
///
/// # Errors
/// The node's or the store's.
pub(crate) fn write_blueprint_touches(
    node: &NodeDb,
    store: &Store,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let blueprints = MAIN_FIELDS_PARTITION + 1..=PACKAGE_AUTH_TEMPLATE_PARTITION;
    for (package, by_version) in last_writes(store, blueprints)? {
        for (version, keys) in by_version {
            let counts = [
                &mut report.blueprint_touches,
                &mut report.blueprint_versions_confirmed,
                &mut report.blueprint_keys_unconfirmed,
                &mut report.blueprint_versions_unverifiable,
            ];
            let written = (&package, version, &keys[..]);
            push_touches(node, &mut out, written, touch_rows, counts)?;
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
#[path = "blueprints_seed_tests.rs"]
mod tests;
