//! A package's details: its codes, blueprints and schemas as their own pages list them, the first
//! of each, and its first code again beside them.

use radix_common::address::AddressBech32Encoder;
use radix_common::prelude::NodeId;
use radixd_index_store::View;
use serde::Serialize;
use serde_json::{Value, json};

use crate::blueprints::blueprints_cut;
use crate::codes::codes_cut;
use crate::entity_schemas::schemas_page;
use crate::nf_data::DataError;
use crate::paging::Cut;

/// The Gateway's `DefaultHeavyCollectionsPageSize`: what it gives of each collection here.
const FIRST_PAGE: (i32, i32) = (0, 10);

/// The details of `package` at `at`, but for its royalty vault's balance and its roles.
///
/// # Errors
/// The store's; a malformed row or substate; or [`DataError::Malformed`] for a package with no
/// code (the Gateway fails on it too: a package is published with one).
pub(super) fn package_details(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    package: &NodeId,
    at: u64,
) -> Result<Value, DataError> {
    let codes = codes_cut(store, package, at, FIRST_PAGE)?;
    let first = codes
        .as_ref()
        .and_then(|(_, _, items)| items.first())
        .ok_or(DataError::Malformed)?;
    let mut details = json!({
        "type": "Package",
        "vm_type": first.vm_type,
        "code_hash_hex": first.code_hash_hex,
        "code_hex": first.code_hex,
    });
    details["codes"] = collection(codes)?;
    let blueprints = blueprints_cut(store, enc, package, at, FIRST_PAGE)?;
    details["blueprints"] = collection(blueprints)?;
    details["schemas"] = collection(schemas_page(store, package, at, FIRST_PAGE)?)?;
    Ok(details)
}

/// A collection as the Gateway writes it: with nothing in it, no `total_count` either.
fn collection<T: Serialize>(cut: Option<Cut<T>>) -> Result<Value, DataError> {
    let Some((total_count, next_cursor, items)) = cut else {
        return Ok(json!({"items": []}));
    };
    let items = serde_json::to_value(items).map_err(|_| DataError::Malformed)?;
    let mut told = json!({"total_count": total_count, "items": items});
    if let Some(cursor) = next_cursor {
        told["next_cursor"] = json!(cursor);
    }
    Ok(told)
}

#[cfg(test)]
#[path = "package_tests.rs"]
mod tests;
