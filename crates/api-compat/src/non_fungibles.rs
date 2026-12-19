//! `POST /state/entity/page/non-fungibles`: an entity's non-fungible resources, globally or per
//! vault, with the ids each vault holds when `non_fungible_include_nfids` asks for them.
//!
//! The Gateway's rules (`EntityStateQuerier.EntityNonFungibleResourcesPage`,
//! `EntityNonFungibleResourcesAndVaultsPagedQuery`, `NonFungibleVaultContentsPagedQuery`):
//! - resources and vaults come in the fungibles page's order (first seen, row id, newest
//!   first), 100 resources and 100 vaults per resource a page;
//! - a vault's `total_count` is its count of ids, and a `Global` item's `amount` the sum;
//! - a vault's ids come newest first by when the id first entered that vault (an id that
//!   left and came back keeps its first place), 100 of them, with a cursor when there are
//!   more.
//!
//! Known differences, besides the fungibles page's:
//! - an index seeded from a node's state counts an id that left a vault and came back from its
//!   return (see the seed's report);
//! - the Gateway reads at most 50 000 of a page's id entries, left ones included, before
//!   stopping; here the walk goes on until a page is full.

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::scrypto_decode;
use radix_common::math::Decimal;
use radix_common::prelude::NonFungibleLocalId;
use radix_common::types::NodeId;
use radixd_index_store::{Store, Table, decode_nf_order_value};

use crate::fungibles::{
    FungiblesError, PAGE_SIZE, VaultRow, by_resource, encode, encode_cursor, resource_vaults,
    start_of,
};
use crate::model::{
    LedgerState, NonFungibleIdsPage, NonFungibleItem, NonFungibleResourceVaultsPage,
    NonFungibleVaultItem, NonFungibleVaultsPage, NonFungiblesPage,
};

/// The request's choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NonFungiblesRequest<'a> {
    pub address: &'a str,
    /// `aggregation_level: Vault`.
    pub per_vault: bool,
    /// `opt_ins.non_fungible_include_nfids` (read only per vault, as the Gateway does).
    pub include_ids: bool,
    pub cursor: Option<&'a str>,
}

/// The page from the entity's non-fungible vaults; ids are read from `store`.
///
/// # Errors
/// [`FungiblesError`]: a bad cursor, an address that does not encode, a count that is not a
/// whole number of ids, or the store's.
pub(crate) fn non_fungibles_page(
    store: &Store,
    rows: Vec<VaultRow>,
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    request: &NonFungiblesRequest<'_>,
) -> Result<NonFungiblesPage, FungiblesError> {
    let resources = by_resource(rows);
    let total_count = resources.len() as u64;
    let from = start_of(&resources, request.cursor);
    let rest = resources.get(from..).unwrap_or_default();
    let next_cursor = rest.get(PAGE_SIZE).map(|(key, _)| encode_cursor(key));
    let items = rest
        .iter()
        .take(PAGE_SIZE)
        .map(|((_, resource), vaults)| item(store, enc, resource, vaults, request))
        .collect::<Result<_, _>>()?;
    Ok(NonFungiblesPage {
        ledger_state,
        total_count,
        next_cursor,
        items,
        address: request.address.to_owned(),
    })
}

/// `POST /state/entity/page/non-fungible-vaults`: the entity's vaults of one resource, newest
/// first, 100 a page, each with its ids when `include_ids` asks for them.
///
/// # Errors
/// As [`non_fungibles_page`].
pub(crate) fn resource_vaults_page(
    store: &Store,
    rows: Vec<VaultRow>,
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    (owner, resource): (&NodeId, &NodeId),
    (cursor, include_ids): (Option<&str>, bool),
) -> Result<NonFungibleResourceVaultsPage, FungiblesError> {
    let (total_count, page, next_cursor) = resource_vaults(rows, resource, cursor)?;
    let items = page
        .iter()
        .map(|v| vault_item(store, enc, v, include_ids))
        .collect::<Result<_, _>>()?;
    Ok(NonFungibleResourceVaultsPage {
        ledger_state,
        total_count,
        next_cursor,
        items,
        address: encode(enc, owner)?,
        resource_address: encode(enc, resource)?,
    })
}

/// `POST /state/entity/page/non-fungible-vault/ids`: `limit` of a vault's ids from `cursor`.
///
/// The vault is looked for among `rows`, those of the entity holding it; `owner` and `resource`
/// are only echoed (the Gateway reads any vault's ids, whoever holds it and whatever resource is
/// asked). A vault not among them (unknown, or a fungible one) gets an empty page.
///
/// # Errors
/// As [`non_fungibles_page`].
pub(crate) fn ids_page(
    store: &Store,
    rows: &[VaultRow],
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    (owner, resource, vault): (&NodeId, &NodeId, &NodeId),
    (cursor, limit): (Option<&str>, usize),
) -> Result<NonFungibleIdsPage, FungiblesError> {
    // A cursor that is not one of this route's starts at the first page, as the Gateway reads a
    // cursor it cannot decode.
    let from = cursor.and_then(|cursor| id_cursor_key(vault, cursor));
    let held = rows.iter().find(|r| r.vault == *vault);
    let (total_count, items, next_cursor) = match held {
        Some(row) => {
            let (ids, next) = held_ids(store, vault, from, limit)?;
            (count(row.amount)?, ids, next)
        }
        None => (0, Vec::new(), None),
    };
    Ok(NonFungibleIdsPage {
        ledger_state,
        total_count,
        next_cursor,
        items,
        address: encode(enc, owner)?,
        resource_address: encode(enc, resource)?,
    })
}

fn count(amount: Decimal) -> Result<u64, FungiblesError> {
    amount
        .to_string()
        .parse()
        .map_err(|_| FungiblesError::BadRow(format!("count of ids {amount}")))
}

fn item(
    store: &Store,
    enc: &AddressBech32Encoder,
    resource: &NodeId,
    vaults: &[VaultRow],
    request: &NonFungiblesRequest<'_>,
) -> Result<NonFungibleItem, FungiblesError> {
    let resource_address = encode(enc, resource)?;
    if !request.per_vault {
        let mut amount = 0u64;
        for v in vaults {
            amount = amount
                .checked_add(count(v.amount)?)
                .ok_or(FungiblesError::Overflow)?;
        }
        return Ok(NonFungibleItem::Global {
            resource_address,
            amount,
            last_updated_at_state_version: vaults.iter().map(|v| v.last_updated).max().unwrap_or(0),
        });
    }
    let next_cursor = vaults
        .get(PAGE_SIZE)
        .map(|v| encode_cursor(&(v.created, v.vault)));
    let items = vaults
        .iter()
        .take(PAGE_SIZE)
        .map(|v| vault_item(store, enc, v, request.include_ids))
        .collect::<Result<_, _>>()?;
    Ok(NonFungibleItem::Vault {
        resource_address,
        vaults: NonFungibleVaultsPage {
            total_count: vaults.len() as u64,
            next_cursor,
            items,
        },
    })
}

fn vault_item(
    store: &Store,
    enc: &AddressBech32Encoder,
    v: &VaultRow,
    include_ids: bool,
) -> Result<NonFungibleVaultItem, FungiblesError> {
    let (items, next_cursor) = if include_ids {
        let (ids, next) = held_ids(store, &v.vault, None, PAGE_SIZE)?;
        (Some(ids), next)
    } else {
        (None, None)
    };
    Ok(NonFungibleVaultItem {
        total_count: count(v.amount)?,
        next_cursor,
        items,
        vault_address: encode(enc, &v.vault)?,
        last_updated_at_state_version: v.last_updated,
    })
}

/// Entries read from the store at a time while looking for held ids.
const ID_READ: usize = 256;

/// Up to `n` ids the vault holds, newest first from `from` (an `nf_order` key, inclusive),
/// written as the Gateway writes them, and the cursor of the next one if there is one.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn held_ids(
    store: &Store,
    vault: &NodeId,
    from: Option<Vec<u8>>,
    n: usize,
) -> Result<(Vec<String>, Option<String>), FungiblesError> {
    let prefix = vault.as_bytes();
    let mut ids = Vec::new();
    let mut start = from;
    loop {
        let rows = store.scan_prefix_rev(Table::NfOrder, prefix, start.as_deref(), ID_READ)?;
        let read = rows.len();
        for (key, value) in rows {
            let bad = || FungiblesError::BadRow(hex::encode(&key));
            let (held, id) = decode_nf_order_value(&value).ok_or_else(bad)?;
            if held {
                if ids.len() == n {
                    let place = key.get(prefix.len()..).ok_or_else(bad)?;
                    return Ok((ids, Some(crate::fungibles::cursor_text(place))));
                }
                let id: NonFungibleLocalId = scrypto_decode(id).map_err(|_| bad())?;
                ids.push(id.to_string());
            }
            // Every key read, held or not: a read of only ids that left goes on below them.
            start = Some(key);
        }
        // Go on below the last key read (the scan's start is inclusive); a full read read one.
        let more = read == ID_READ && start.as_mut().is_some_and(|last| step_back(last));
        if !more {
            return Ok((ids, None));
        }
    }
}

/// `key` minus one, as a big-endian number of its length: the greatest key of that length
/// below it (`nf_order` keys all have one length). `false` when `key` is all zeros.
fn step_back(key: &mut [u8]) -> bool {
    for byte in key.iter_mut().rev() {
        if *byte > 0 {
            *byte -= 1;
            return true;
        }
        *byte = 0xff;
    }
    false
}

/// An id cursor back into the `nf_order` key it names, for `vault`.
#[must_use]
pub(crate) fn id_cursor_key(vault: &NodeId, cursor: &str) -> Option<Vec<u8>> {
    let place = crate::fungibles::cursor_bytes(cursor)?;
    (place.len() == 12).then(|| [vault.as_bytes(), &place[..]].concat())
}

#[cfg(test)]
#[path = "non_fungibles/tests/mod.rs"]
mod tests;
