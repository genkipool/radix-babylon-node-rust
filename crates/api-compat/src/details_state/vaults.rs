//! Vault amounts at a version: a component's royalty vault and the vaults a state refers to.

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::ScryptoValue;
use radix_common::math::{Decimal, I192};
use radix_common::prelude::NodeId;
use radix_common::types::EntityType;
use radixd_index_store::{Store, Table, decode_vault_balance, vault_history_key};
use serde_json::{Value, json};

use super::state_json::node_of;
use super::{MAIN_FIELDS, ROYALTY_FIELDS, encode};
use crate::nf_data::DataError;
use crate::substates::{field_payload, substate_at, unversion};

/// `royalty_vault_balance`, when the entity has a royalty vault whose amount the index knows.
pub(super) fn royalty_balance(
    store: &Store,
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
    store: &Store,
    node: &NodeId,
    at: u64,
) -> Result<Option<NodeId>, DataError> {
    let partition = if node.entity_type() == Some(EntityType::GlobalPackage) {
        MAIN_FIELDS
    } else {
        ROYALTY_FIELDS
    };
    let Some(row) = substate_at(store, node, partition, &[0], at)? else {
        return Ok(None);
    };
    let Some(ScryptoValue::Tuple { fields }) = field_payload(&row).and_then(unversion) else {
        return Err(DataError::Malformed);
    };
    fields
        .first()
        .and_then(node_of)
        .map(Some)
        .ok_or(DataError::Malformed)
}

/// A vault's amount at `at`: from its balance history, or its current balance when that was
/// written at or before `at`; `None` when the index cannot tell.
fn vault_amount_at(store: &Store, vault: &NodeId, at: u64) -> Result<Option<Decimal>, DataError> {
    let probe = vault_history_key(vault.as_bytes(), at);
    if let Some((_, balance)) = store
        .last_at_or_before(Table::VaultHistory, &probe)?
        .filter(|(k, _)| k.starts_with(vault.as_bytes()))
    {
        let attos: [u8; 24] = balance
            .as_slice()
            .try_into()
            .map_err(|_| DataError::Malformed)?;
        return Ok(Some(Decimal::from_attos(I192::from_le_bytes(&attos))));
    }
    let Some(row) = store.lookup(Table::VaultBalance, vault.as_bytes())? else {
        return Ok(None);
    };
    let (attos, written) = decode_vault_balance(&row).ok_or(DataError::Malformed)?;
    Ok((written <= at).then(|| Decimal::from_attos(I192::from_le_bytes(&attos))))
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
