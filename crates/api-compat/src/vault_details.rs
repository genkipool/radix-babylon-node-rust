//! An internal vault's `details` in `/state/entity/details`, as `EntityStateQuerier.EntityDetails`
//! writes them: `FungibleVault` (its resource and amount) or `NonFungibleVault` (its resource,
//! its count of ids and, with `non_fungible_include_nfids`, its first ids, newest first).
//!
//! The index keeps a vault's counts of ids over time, but only the ids it holds now: at an
//! earlier version they are answered while they are still those of then, and else refused, as
//! the ids page refuses them.

use radix_common::address::AddressBech32Encoder;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{Rows, Table, View, decode_vault_balance};
use serde_json::{Value, json};

use crate::fungibles::{FungiblesError, PAGE_SIZE, encode, no_transaction_since};
use crate::location::holder;
use crate::lockers::balance_at;
use crate::non_fungibles::held_ids;

/// Why a vault's `details` cannot be given.
#[derive(Debug)]
pub(crate) enum VaultDetailsError {
    /// The store's, a malformed row, or an address that does not encode.
    Unread(FungiblesError),
    /// The ids are asked at a version since which they may have changed.
    IdsChanged,
}

impl<E: Into<FungiblesError>> From<E> for VaultDetailsError {
    fn from(e: E) -> Self {
        Self::Unread(e.into())
    }
}

/// Whether a non-fungible vault holds the ids it held at `at`: neither its count of ids was
/// written since, nor its owner's vaults' ids changed (a vault may swap one id for another in
/// one transaction: the count, which stays the same, is then not written).
fn ids_unchanged_since(
    store: &View<'_>,
    vault: &NodeId,
    (at, count_written): (u64, u64),
) -> Result<bool, FungiblesError> {
    if store.cursor()?.is_none_or(|top| at >= top) {
        return Ok(true);
    }
    let bad = || FungiblesError::BadRow(format!("vault {}", hex::encode(vault.as_bytes())));
    let last_written = match store.lookup(Table::VaultBalance, vault.as_bytes())? {
        Some(row) => decode_vault_balance(&row).ok_or_else(bad)?.1,
        // Deleted since.
        None => return Ok(false),
    };
    // A vault whose owner the index does not know cannot be told unchanged.
    let Some(owner) = holder(store, vault).map_err(|_| bad())? else {
        return Ok(false);
    };
    Ok(last_written == count_written && no_transaction_since(store, &owner, at)?)
}

/// The vault's `details` at `at`; `None` for an entity that is no vault, or a vault whose
/// resource or balance the index does not hold then. `ids_share`, when a non-fungible vault's ids
/// are asked, is the most of its id entries to read.
///
/// # Errors
/// [`VaultDetailsError`].
pub(crate) fn vault_details(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    vault: &NodeId,
    at: u64,
    ids_share: Option<usize>,
) -> Result<Option<Value>, VaultDetailsError> {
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
    if let Some(share) = ids_share {
        if !ids_unchanged_since(store, vault, (at, written))? {
            return Err(VaultDetailsError::IdsChanged);
        }
        let (ids, next_cursor) = held_ids(store, vault, None, (PAGE_SIZE, share))?;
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
