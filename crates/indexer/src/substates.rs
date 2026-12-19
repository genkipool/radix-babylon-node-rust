//! The substates entity details read, each write kept with its version, and what packages' pages
//! need besides: the blueprints and code hashes each transaction touches, and the original code.

use radixd_index_store::{Batch, Table, package_blueprint_touch_key, substate_key};
use radixd_ingest::{blueprint_touches, code_touches, original_codes, substate_writes};
use radixd_ledger_types::LedgerTransactionReceipt;

use super::IndexError;

/// One transaction's writes to the substates entity details read, each kept with its version
/// (a deletion as an empty value).
/// With them, the blueprints and code hashes each package's pages move first (see
/// [`blueprint_touches`] and [`code_touches`]), and the original code written, once per hash.
///
/// # Errors
/// [`IndexError::Substate`] when an original code substate does not decode.
pub(super) fn index_substates(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
) -> Result<(), IndexError> {
    for write in substate_writes(receipt) {
        batch.put(
            Table::Substate,
            substate_key(write.node.as_bytes(), write.partition, &write.key, version),
            write.value.unwrap_or_default(),
        );
    }
    for (package, keys) in blueprint_touches(receipt) {
        for (place, key) in (0u32..).zip(keys) {
            batch.put(
                Table::PackageBlueprintTouch,
                package_blueprint_touch_key(package.as_bytes(), version, place),
                key,
            );
        }
    }
    for (package, touches) in code_touches(receipt) {
        for (place, touch) in (0u32..).zip(touches) {
            batch.put(
                Table::PackageCodeTouch,
                package_blueprint_touch_key(package.as_bytes(), version, place),
                [&touch.hash[..], &[u8::from(touch.deleted)]].concat(),
            );
        }
    }
    let codes = original_codes(receipt)
        .map_err(|_| IndexError::Substate(version, "an original code entry".into()))?;
    for (hash, code) in codes {
        batch.put(Table::PackageCode, hash.to_vec(), code);
    }
    Ok(())
}

#[cfg(test)]
#[path = "substates_tests.rs"]
mod tests;
