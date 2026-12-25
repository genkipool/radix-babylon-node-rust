//! The order of each package's codes in the seed, and the codes themselves. The Gateway lists a
//! package's code hashes by their last write, newest first, and within one transaction
//! backwards from the order its receipt first names them (see `radixd_ingest::code_touches`).
//! The substates pass dates each code's VM type by its leaf (a code's VM type and original code
//! are written together); this pass groups them by that date, reads that version's receipt for
//! the places, and copies each original code from the node's state once per hash. Earlier
//! writes, and deleted codes, are not in the node's state.

use std::collections::BTreeSet;

use radix_common::prelude::NodeId;
use radixd_index_store::{Store, Table, code_touch_value};
use radixd_ingest::{
    PACKAGE_ORIGINAL_CODE_PARTITION, PACKAGE_VM_TYPE_PARTITION, code_hash_of_key, code_touches,
    original_code,
};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::blueprints_seed::{Dated, dated_items, last_writes, push_touches, rows_in_order};
use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::SeedRow;
use crate::{SeedFailure, SeedReport};

/// The touch rows of `package`'s code hashes `hashes` (key order), last written at `version`,
/// with that version's receipt when the node keeps it: every hash the receipt names for the
/// package and does not delete, in its order, then those it does not name.
#[must_use]
pub(crate) fn touch_rows(
    package: &NodeId,
    version: u64,
    hashes: &[[u8; 32]],
    receipt: Option<&LedgerTransactionReceipt>,
) -> (Vec<SeedRow>, Dated) {
    let named = receipt.map(|r| {
        let of_package = code_touches(r).into_iter().find(|(n, _)| n == package);
        let touches = of_package.map(|(_, touches)| touches).unwrap_or_default();
        touches
            .into_iter()
            .filter(|t| !t.deleted)
            .map(|t| t.hash)
            .collect()
    });
    let (items, dated) = dated_items(named, hashes);
    let values = items.iter().map(|hash| code_touch_value(hash, false));
    let table = Table::PackageCodeTouch;
    (rows_in_order(table, package, version, values), dated)
}

/// Writes every package's code touches and each code once (see the module's notes).
///
/// # Errors
/// The node's or the store's; [`SeedFailure::NodeLayout`] when a VM type's key is not a code
/// hash or the node's original code entry for it does not decode.
pub(crate) fn write_code_touches(
    node: &NodeDb,
    store: &Store,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let mut copied: BTreeSet<[u8; 32]> = BTreeSet::new();
    let vm_types = PACKAGE_VM_TYPE_PARTITION..=PACKAGE_VM_TYPE_PARTITION;
    for (package, by_version) in last_writes(store, vm_types)? {
        for (version, keys) in by_version {
            let mut hashes = Vec::with_capacity(keys.len());
            for key in &keys {
                let hash = code_hash_of_key(key).ok_or_else(|| {
                    SeedFailure::NodeLayout(format!("{package:?}: a VM type key not a code hash"))
                })?;
                hashes.push(hash);
                if copied.contains(&hash) {
                    continue;
                }
                let entry = node.substate(
                    &package,
                    PACKAGE_ORIGINAL_CODE_PARTITION,
                    &NodeDb::map_sort_key(key),
                )?;
                let code = entry
                    .map(|e| original_code(&e))
                    .transpose()
                    .map_err(|_| {
                        SeedFailure::NodeLayout(format!("{package:?}: an original code entry"))
                    })?
                    .flatten();
                match code {
                    Some(code) => {
                        report.codes_kept += 1;
                        report.code_bytes += code.len() as u64;
                        copied.insert(hash);
                        out.push((Table::PackageCode, hash.to_vec(), code))?;
                    }
                    None => report.codes_missing += 1,
                }
            }
            let counts = [
                &mut report.code_touches,
                &mut report.code_versions_confirmed,
                &mut report.code_keys_unconfirmed,
                &mut report.code_versions_unverifiable,
            ];
            let written = (&package, version, &hashes[..]);
            push_touches(node, &mut out, written, touch_rows, counts)?;
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
#[path = "codes_seed_tests.rs"]
mod tests;
