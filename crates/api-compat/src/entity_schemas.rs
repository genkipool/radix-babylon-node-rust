//! `/state/entity/page/schemas` from the index, as the Gateway's `EntityStateQuerier.EntitySchema`
//! answers it: the schemas an entity stores, the last stored first and, within a transaction,
//! backwards from its receipt's order (its `schema_entry_aggregate_history`), cut as its query
//! slices that array. Each is given without its version wrapper, as the Core API tells it.

use radix_common::prelude::NodeId;
use radixd_index_store::{Rows, Table, View, decode_first_seen_order_key, schema_row_key};
use radixd_ingest::unversioned;
use serde::Serialize;

use crate::model::LedgerState;
use crate::nf_data::DataError;
use crate::paging::{Cut, cut_page};

/// `EntitySchemaCollectionItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SchemaItem {
    pub schema_hash_hex: String,
    pub schema_hex: String,
}

/// `StateEntitySchemaPageResponse`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct SchemaPage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<SchemaItem>,
    pub address: String,
}

/// The hashes of the schemas `entity` stored at or before `at`, in the Gateway's order.
fn schema_order(store: &View<'_>, entity: &NodeId, at: u64) -> Result<Vec<[u8; 32]>, DataError> {
    let mut hashes = Vec::new();
    for (row, _) in store.scan_prefix(Table::SchemaOrder, entity.as_bytes())? {
        let (_, version, _, hash) =
            decode_first_seen_order_key(&row).ok_or(DataError::Malformed)?;
        if version > at {
            // Rows come in version order: none further is at or before `at`.
            break;
        }
        hashes.push(hash.try_into().map_err(|_| DataError::Malformed)?);
    }
    hashes.reverse();
    Ok(hashes)
}

/// The schema `entity` stores under `hash`.
fn schema_item(
    store: &View<'_>,
    entity: &NodeId,
    hash: &[u8; 32],
) -> Result<SchemaItem, DataError> {
    let schema = store
        .lookup(Table::Schema, &schema_row_key(entity.as_bytes(), hash))?
        .ok_or(DataError::Malformed)?;
    let schema = unversioned(&schema).map_err(|_| DataError::Malformed)?;
    Ok(SchemaItem {
        schema_hash_hex: hex::encode(hash),
        schema_hex: hex::encode(schema),
    })
}

/// A page of the schemas `entity` has at `at`, `page` its offset and limit (see [`cut_page`]).
///
/// # Errors
/// The store's, a malformed row, or a listed schema the index does not hold (it writes both
/// together).
pub(crate) fn schemas_page(
    store: &View<'_>,
    entity: &NodeId,
    at: u64,
    page: (i32, i32),
) -> Result<Option<Cut<SchemaItem>>, DataError> {
    let all = schema_order(store, entity, at)?;
    cut_page(&all, page, |hash| schema_item(store, entity, hash))
}

#[cfg(test)]
#[path = "entity_schemas_tests.rs"]
mod tests;
