//! `/state/package/page/codes` from the index, as the Gateway's `PackageQuerier` answers it: the
//! package's code hashes at the asked version by their last write, newest first, a deleted one
//! left out (its `package_code_aggregate_history`, rebuilt from `package_code_touch`), cut as
//! its query slices that array, each with its VM type (the substate the index keeps) and its
//! original code (kept once per hash).

use radix_common::prelude::*;
use radixd_index_store::{Rows, Table, View, decode_code_touch};
use radixd_ingest::{PACKAGE_VM_TYPE_PARTITION, vm_type_name};
use serde::Serialize;

use crate::model::LedgerState;
use crate::nf_data::DataError;
use crate::package_touches::last_touches;
use crate::paging::page_bounds;
use crate::substates::substate_at;

/// `PackageCodeCollectionItem`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CodeItem {
    pub vm_type: &'static str,
    pub code_hash_hex: String,
    pub code_hex: String,
}

/// `StatePackageCodePageResponse`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CodePage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<CodeItem>,
    pub package_address: String,
}

/// The package's code hashes at `at`, in the Gateway's order: by each one's last write at or
/// before `at`, newest first, and within a transaction from the last named to the first; one
/// whose last write deleted it is not listed.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn code_order(
    store: &View<'_>,
    package: &NodeId,
    at: u64,
) -> Result<Vec<[u8; 32]>, DataError> {
    let table = (Table::PackageCodeTouch, package);
    Ok(last_touches(store, table, at, decode_code_touch)?
        .into_iter()
        .filter(|(_, deleted)| !deleted)
        .map(|(hash, _)| hash)
        .collect())
}

/// One code's item at `at`.
///
/// # Errors
/// The store's; a malformed substate; or [`DataError::Malformed`] when the index holds no VM
/// type or code for a hash its touches list (the indexer writes all three together).
pub(crate) fn code_item(
    store: &View<'_>,
    package: &NodeId,
    hash: &[u8; 32],
    at: u64,
) -> Result<CodeItem, DataError> {
    let key = scrypto_encode(&Hash(*hash)).map_err(|_| DataError::Malformed)?;
    let vm_type = substate_at(store, package, PACKAGE_VM_TYPE_PARTITION, &key, at)?
        .map(|s| vm_type_name(&s).map_err(|_| DataError::Malformed))
        .transpose()?
        .flatten()
        .ok_or(DataError::Malformed)?;
    let code = store
        .lookup(Table::PackageCode, hash)?
        .ok_or(DataError::Malformed)?;
    Ok(CodeItem {
        vm_type,
        code_hash_hex: hex::encode(hash),
        code_hex: hex::encode(code),
    })
}

/// A page of the package's codes at `state`, from `offset` (see
/// [`crate::account_rules::read_offset`]), at most `limit` items; `None` when it is empty (the
/// Gateway's querier then returns null: a 404).
///
/// # Errors
/// The store's, or a malformed row or substate.
pub(crate) fn codes_page(
    store: &View<'_>,
    (package, address): (&NodeId, String),
    state: LedgerState,
    (offset, limit): (i32, i32),
) -> Result<Option<CodePage>, DataError> {
    let all = code_order(store, package, state.state_version)?;
    let (start, end, total_count, next_cursor) = page_bounds(offset, limit, all.len());
    let items = all
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .map(|hash| code_item(store, package, hash, state.state_version))
        .collect::<Result<Vec<_>, _>>()?;
    if items.is_empty() {
        return Ok(None);
    }
    Ok(Some(CodePage {
        ledger_state: state,
        total_count,
        next_cursor,
        items,
        package_address: address,
    }))
}

#[cfg(test)]
#[path = "codes_tests.rs"]
mod tests;
