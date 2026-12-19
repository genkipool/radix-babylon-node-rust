//! The order of each package's blueprints in the seed. The Gateway lists a package's blueprints
//! by their last write, newest first, and within one transaction backwards from the order its
//! receipt first names them (see `radixd_ingest::blueprint_touches`). The substates pass dates
//! each blueprint's definition, dependencies, royalty config and auth template by its leaf;
//! this pass takes each blueprint's newest of those dates and reads that version's receipt for
//! the places. Earlier writes are not in the node's state.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use radix_common::prelude::{EntityType, NodeId};
use radixd_index_store::{Store, Table, package_blueprint_touch_key};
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
        let Some((head, version)) = row.split_last_chunk::<8>() else {
            continue;
        };
        let Some((node, rest)) = head.split_first_chunk::<{ NodeId::LENGTH }>() else {
            continue;
        };
        let Some((&partition, key)) = rest.split_first() else {
            continue;
        };
        if !partitions.contains(&partition) {
            continue;
        }
        let version = u64::from_be_bytes(*version);
        let slot = newest.entry((NodeId(*node), key.to_vec())).or_default();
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

/// The touch rows of `package`'s blueprints `keys` (key order), last written at `version`,
/// with that version's receipt when the node keeps it: every blueprint the receipt names for
/// the package, in its order, then those it does not.
#[must_use]
pub(crate) fn touch_rows(
    package: &NodeId,
    version: u64,
    keys: &[Vec<u8>],
    receipt: Option<&LedgerTransactionReceipt>,
) -> (Vec<SeedRow>, Dated) {
    let named: Vec<Vec<u8>> = receipt
        .map(|r| {
            blueprint_touches(r)
                .into_iter()
                .find(|(n, _)| n == package)
                .map(|(_, keys)| keys)
                .unwrap_or_default()
        })
        .unwrap_or_default();
    let missing: Vec<&Vec<u8>> = keys.iter().filter(|k| !named.contains(k)).collect();
    let dated = match (receipt, missing.len() as u64) {
        (None, _) => Dated::Unverifiable,
        (Some(_), 0) => Dated::Confirmed,
        (Some(_), n) => Dated::Unconfirmed(n),
    };
    let rows = (0u32..)
        .zip(named.iter().chain(missing))
        .map(|(place, key)| {
            (
                Table::PackageBlueprintTouch,
                package_blueprint_touch_key(package.as_bytes(), version, place),
                key.clone(),
            )
        })
        .collect();
    (rows, dated)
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
            let receipt = decoded_receipt(node, version)?;
            let (rows, dated) = touch_rows(&package, version, &keys, receipt.as_ref());
            match dated {
                Dated::Confirmed => report.blueprint_versions_confirmed += 1,
                Dated::Unconfirmed(n) => report.blueprint_keys_unconfirmed += n,
                Dated::Unverifiable => report.blueprint_versions_unverifiable += 1,
            }
            report.blueprint_touches += rows.len() as u64;
            for row in rows {
                out.push(row)?;
            }
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
#[path = "blueprints_seed_tests.rs"]
mod tests;
