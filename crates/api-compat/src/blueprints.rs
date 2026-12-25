//! `/state/package/page/blueprints` from the index, as the Gateway's `PackageQuerier` answers it:
//! the package's blueprints at the asked version by their last write, newest first (its
//! `package_blueprint_aggregate_history`, rebuilt from `package_blueprint_touch`), cut as its
//! query slices that array, each with its definition, dependencies, auth template and royalty
//! config read from the substates the index keeps.

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::{
    AuthConfig, BlueprintDefinition, BlueprintDependencies, BlueprintVersionKey,
};
use radix_engine_interface::prelude::PackageRoyaltyConfig;
use radixd_index_store::{Table, View};
use radixd_ingest::{
    BLUEPRINT_DEFINITIONS_PARTITION, PACKAGE_AUTH_TEMPLATE_PARTITION, decode_versioned, entry_parts,
};
use serde::Serialize;
use serde_json::Value;

use crate::blueprint_json::{auth_config_json, definition_json, royalty_config_json};
use crate::model::LedgerState;
use crate::nf_data::DataError;
use crate::package_touches::last_touches;
use crate::paging::page_bounds;
use crate::substates::substate_at;

const DEPENDENCIES_PARTITION: u8 = BLUEPRINT_DEFINITIONS_PARTITION + 1;
const ROYALTY_PARTITION: u8 = BLUEPRINT_DEFINITIONS_PARTITION + 2;

/// `PackageBlueprintCollectionItem`. The Gateway writes no null field.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct BlueprintItem {
    pub name: String,
    pub version: String,
    pub definition: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependant_entities: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_template: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_template_is_locked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub royalty_config: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub royalty_config_is_locked: Option<bool>,
}

/// `StatePackageBlueprintPageResponse`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct BlueprintPage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<BlueprintItem>,
    pub package_address: String,
}

/// The package's blueprint keys (`BlueprintVersionKey` SBOR) at `at`, in the Gateway's order:
/// by each one's last write at or before `at`, newest first, and within a transaction from the
/// last named to the first.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn blueprint_order(
    store: &View<'_>,
    package: &NodeId,
    at: u64,
) -> Result<Vec<Vec<u8>>, DataError> {
    let table = (Table::PackageBlueprintTouch, package);
    let named = last_touches(store, table, at, |key| Some((key.to_vec(), ())))?;
    Ok(named.into_iter().map(|(key, ())| key).collect())
}

/// A blueprint entry's value and lock at `at`; `None` when it holds none then.
fn entry_at<T: ScryptoDecode>(
    store: &View<'_>,
    package: &NodeId,
    partition: u8,
    key: &[u8],
    at: u64,
) -> Result<Option<(T, bool)>, DataError> {
    let Some(substate) = substate_at(store, package, partition, key, at)? else {
        return Ok(None);
    };
    let (payload, locked) = entry_parts(&substate).map_err(|_| DataError::Malformed)?;
    let Some(payload) = payload else {
        return Ok(None);
    };
    let value = decode_versioned(&payload).map_err(|_| DataError::Malformed)?;
    Ok(Some((value, locked)))
}

/// The definitions of the package's blueprints at `at`, with their names.
///
/// # Errors
/// The store's, or a malformed row or substate.
pub(crate) fn definitions(
    store: &View<'_>,
    package: &NodeId,
    at: u64,
) -> Result<Vec<(String, BlueprintDefinition)>, DataError> {
    let mut out = Vec::new();
    for key in blueprint_order(store, package, at)? {
        let name: BlueprintVersionKey = scrypto_decode(&key).map_err(|_| DataError::Malformed)?;
        if let Some((definition, _)) =
            entry_at(store, package, BLUEPRINT_DEFINITIONS_PARTITION, &key, at)?
        {
            out.push((name.blueprint, definition));
        }
    }
    Ok(out)
}

/// One blueprint's item at `at`; `None` when its definition is not there then.
///
/// # Errors
/// The store's, or a malformed row or substate.
pub(crate) fn blueprint_item(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    package: &NodeId,
    key: &[u8],
    at: u64,
) -> Result<Option<BlueprintItem>, DataError> {
    let name_and_version: BlueprintVersionKey =
        scrypto_decode(key).map_err(|_| DataError::Malformed)?;
    let Some((definition, _)) =
        entry_at::<BlueprintDefinition>(store, package, BLUEPRINT_DEFINITIONS_PARTITION, key, at)?
    else {
        return Ok(None);
    };
    let dependencies =
        entry_at::<BlueprintDependencies>(store, package, DEPENDENCIES_PARTITION, key, at)?
            .map(|(d, _)| {
                d.dependencies
                    .iter()
                    .map(|a| enc.encode(a.as_node_id().as_bytes()))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
            .map_err(|_| DataError::Malformed)?;
    let royalty = entry_at::<PackageRoyaltyConfig>(store, package, ROYALTY_PARTITION, key, at)?;
    let auth = entry_at::<AuthConfig>(store, package, PACKAGE_AUTH_TEMPLATE_PARTITION, key, at)?;
    let auth_template = auth
        .as_ref()
        .map(|(a, _)| auth_config_json(enc, a).ok_or(DataError::Malformed))
        .transpose()?;
    let v = name_and_version.version;
    Ok(Some(BlueprintItem {
        name: name_and_version.blueprint,
        version: format!("{}.{}.{}", v.major, v.minor, v.patch),
        definition: definition_json(&definition).ok_or(DataError::Malformed)?,
        dependant_entities: dependencies,
        auth_template,
        auth_template_is_locked: auth.map(|(_, locked)| locked),
        royalty_config: royalty.as_ref().map(|(r, _)| royalty_config_json(r)),
        royalty_config_is_locked: royalty.map(|(_, locked)| locked),
    }))
}

/// A page of the package's blueprints at `state`, from `offset` (see
/// [`crate::account_rules::read_offset`]), at most `limit` items; `None` when it is empty (the
/// Gateway's querier then returns null: a 404).
///
/// # Errors
/// The store's, or a malformed row or substate.
pub(crate) fn blueprints_page(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    (package, address): (&NodeId, String),
    state: LedgerState,
    (offset, limit): (i32, i32),
) -> Result<Option<BlueprintPage>, DataError> {
    let all = blueprint_order(store, package, state.state_version)?;
    let (start, end, total_count, next_cursor) = page_bounds(offset, limit, all.len());
    let mut items = Vec::new();
    for key in all.get(start..end).unwrap_or_default() {
        if let Some(item) = blueprint_item(store, enc, package, key, state.state_version)? {
            items.push(item);
        }
    }
    if items.is_empty() {
        return Ok(None);
    }
    Ok(Some(BlueprintPage {
        ledger_state: state,
        total_count,
        next_cursor,
        items,
        package_address: address,
    }))
}

#[cfg(test)]
#[path = "blueprints_tests.rs"]
mod tests;
