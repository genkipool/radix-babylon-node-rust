//! The order of each package's codes in the seed, and the codes themselves. The Gateway lists a
//! package's code hashes by their last write, newest first, and within one transaction
//! backwards from the order its receipt first names them (see `radixd_ingest::code_touches`).
//! The substates pass dates each code's VM type by its leaf (a code's VM type and original code
//! are written together); this pass groups them by that date, reads that version's receipt for
//! the places, and copies each original code from the node's state once per hash. Earlier
//! writes, and deleted codes, are not in the node's state.

use std::collections::BTreeSet;

use radix_common::prelude::NodeId;
use radixd_index_store::{Store, Table, package_blueprint_touch_key};
use radixd_ingest::{
    PACKAGE_ORIGINAL_CODE_PARTITION, PACKAGE_VM_TYPE_PARTITION, code_hash_of_key, code_touches,
    original_code,
};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::blueprints_seed::{Dated, last_writes};
use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::SeedRow;
use crate::{SeedFailure, SeedReport, decoded_receipt};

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
    let named: Vec<[u8; 32]> = receipt
        .map(|r| {
            code_touches(r)
                .into_iter()
                .find(|(n, _)| n == package)
                .map(|(_, touches)| {
                    touches
                        .into_iter()
                        .filter(|t| !t.deleted)
                        .map(|t| t.hash)
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap_or_default();
    let missing: Vec<&[u8; 32]> = hashes.iter().filter(|h| !named.contains(h)).collect();
    let dated = match (receipt, missing.len() as u64) {
        (None, _) => Dated::Unverifiable,
        (Some(_), 0) => Dated::Confirmed,
        (Some(_), n) => Dated::Unconfirmed(n),
    };
    let rows = (0u32..)
        .zip(named.iter().chain(missing))
        .map(|(place, hash)| {
            (
                Table::PackageCodeTouch,
                package_blueprint_touch_key(package.as_bytes(), version, place),
                [&hash[..], &[0]].concat(),
            )
        })
        .collect();
    (rows, dated)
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
            let receipt = decoded_receipt(node, version)?;
            let (rows, dated) = touch_rows(&package, version, &hashes, receipt.as_ref());
            match dated {
                Dated::Confirmed => report.code_versions_confirmed += 1,
                Dated::Unconfirmed(n) => report.code_keys_unconfirmed += n,
                Dated::Unverifiable => report.code_versions_unverifiable += 1,
            }
            report.code_touches += rows.len() as u64;
            for row in rows {
                out.push(row)?;
            }
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
#[path = "codes_seed_tests.rs"]
mod tests;
