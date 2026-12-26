//! Vault amounts at a version: a component's royalty vault and the vaults a state refers to.

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::ScryptoValue;
use radix_common::math::Decimal;
use radix_common::prelude::NodeId;
use radix_common::types::EntityType;
use radixd_index_store::View;
use radixd_ingest::unversion;
use serde_json::{Value, json};

use super::state_json::node_of;
use crate::address::encode;
use crate::nf_data::DataError;
use crate::substates::substate_at;
use radixd_ingest::field_payload;
use radixd_ingest::{MAIN_FIELDS_PARTITION, ROYALTY_FIELDS_PARTITION};

/// `royalty_vault_balance`, when the entity has a royalty vault whose amount the index knows.
pub(super) fn royalty_balance(
    store: &View<'_>,
    node: &NodeId,
    at: u64,
    details: &mut Value,
) -> Result<(), DataError> {
    if let Some(vault) = royalty_vault(store, node, at)?
        && let Some(amount) = vault_amount_at(store, &vault, at)?
    {
        details["royalty_vault_balance"] = json!(amount.to_string());
    }
    Ok(())
}

/// The vault an entity's royalties are paid into: a package's (its main field 0) or a
/// component's royalty module's (field 0); `None` when it has none.
///
/// # Errors
/// [`DataError`].
pub(crate) fn royalty_vault(
    store: &View<'_>,
    node: &NodeId,
    at: u64,
) -> Result<Option<NodeId>, DataError> {
    let partition = if node.entity_type() == Some(EntityType::GlobalPackage) {
        MAIN_FIELDS_PARTITION
    } else {
        ROYALTY_FIELDS_PARTITION
    };
    let Some(row) = substate_at(store, node, partition, &[0], at)? else {
        return Ok(None);
    };
    let Some(ScryptoValue::Tuple { fields }) = field_payload(&row).ok().and_then(unversion) else {
        return Err(DataError::Malformed);
    };
    fields
        .first()
        .and_then(node_of)
        .map(Some)
        .ok_or(DataError::Malformed)
}

/// A vault's amount at `at` ([`crate::lockers::balance_at`]); `None` when the index cannot tell
/// or the vault was deleted by then.
pub(super) fn vault_amount_at(
    store: &View<'_>,
    vault: &NodeId,
    at: u64,
) -> Result<Option<Decimal>, DataError> {
    Ok(crate::lockers::balance_at(store, vault, at)?.map(|(amount, _)| amount))
}

/// The Core API's `EntityReference` of an internal vault.
pub(super) fn vault_reference(
    enc: &AddressBech32Encoder,
    vault: &NodeId,
) -> Result<Value, DataError> {
    let kind = match vault.entity_type() {
        Some(EntityType::InternalFungibleVault) => "InternalFungibleVault",
        Some(EntityType::InternalNonFungibleVault) => "InternalNonFungibleVault",
        _ => return Err(DataError::Malformed),
    };
    Ok(json!({
        "is_global": false,
        "entity_type": kind,
        "entity_address": encode(enc, vault)?,
    }))
}
