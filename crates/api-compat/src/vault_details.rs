//! An internal vault's `details` in `/state/entity/details`, as `EntityStateQuerier.EntityDetails`
//! writes them: `FungibleVault` (its resource and amount) or `NonFungibleVault` (its resource,
//! its count of ids and, with `non_fungible_include_nfids`, its first ids, newest first).
//!
//! Known difference, as in the non-fungibles page: the ids are those the vault holds now, not
//! at an older `at_ledger_state`.

use radix_common::address::AddressBech32Encoder;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{Rows, Table, View};
use serde_json::{Value, json};

use crate::fungibles::{FungiblesError, PAGE_SIZE, encode};
use crate::lockers::balance_at;
use crate::non_fungibles::held_ids;

/// The vault's `details` at `at`; `None` for an entity that is no vault, or a vault whose
/// resource or balance the index does not hold then.
///
/// # Errors
/// [`FungiblesError`]: the store's, a malformed row, or an address that does not encode.
pub(crate) fn vault_details(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    vault: &NodeId,
    at: u64,
    include_ids: bool,
) -> Result<Option<Value>, FungiblesError> {
    let fungible = match vault.entity_type() {
        Some(EntityType::InternalFungibleVault) => true,
        Some(EntityType::InternalNonFungibleVault) => false,
        _ => return Ok(None),
    };
    let Some(row) = store.lookup(Table::VaultResource, vault.as_bytes())? else {
        return Ok(None);
    };
    let resource: [u8; NodeId::LENGTH] = row
        .as_slice()
        .try_into()
        .map_err(|_| FungiblesError::BadRow("vault_resource".into()))?;
    let Some((amount, written)) = balance_at(store, vault, at)
        .map_err(|e| FungiblesError::BadRow(format!("vault_balance: {e:?}")))?
    else {
        return Ok(None);
    };
    let vault_address = encode(enc, vault)?;
    let resource_address = encode(enc, &NodeId(resource))?;
    if fungible {
        return Ok(Some(json!({
            "resource_address": resource_address,
            "balance": {
                "vault_address": vault_address,
                "amount": amount.to_string(),
                "last_updated_at_state_version": written,
            },
            "type": "FungibleVault",
        })));
    }
    let total_count: u64 = amount
        .to_string()
        .parse()
        .map_err(|_| FungiblesError::BadRow(format!("count of ids {amount}")))?;
    let mut balance = json!({ "total_count": total_count });
    if include_ids {
        let (ids, next_cursor) = held_ids(store, vault, None, PAGE_SIZE)?;
        if let Some(cursor) = next_cursor {
            balance["next_cursor"] = json!(cursor);
        }
        balance["items"] = json!(ids);
    }
    balance["vault_address"] = json!(vault_address);
    balance["last_updated_at_state_version"] = json!(written);
    Ok(Some(json!({
        "resource_address": resource_address,
        "balance": balance,
        "type": "NonFungibleVault",
    })))
}

#[cfg(test)]
#[path = "vault_details_tests.rs"]
mod tests;
