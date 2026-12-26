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
//!   more;
//! - an answer reads at most [`DEFINITIONS_READ_LIMIT`](crate::kv::DEFINITIONS_READ_LIMIT) id entries, left ones included, shared
//!   evenly by the vaults it lists the ids of and some it does not (see [`id_shares`]); a
//!   vault's page that ends there, full or not, has a cursor that goes on.
//!
//! Known differences, besides the fungibles page's:
//! - an index seeded from a node that has pruned receipts counts an id that left a vault and
//!   came back from its return, and lacks those that left before (see the seed's report).

use std::collections::HashSet;

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::scrypto_decode;
use radix_common::math::Decimal;
use radix_common::prelude::NonFungibleLocalId;
use radix_common::types::NodeId;
use radixd_index_store::{Rows, Table, View, decode_nf_order_value};

use crate::fungibles::{
    FungiblesError, PAGE_SIZE, VaultRow, encode, encode_cursor, resource_vaults_page,
    resources_page,
};
use crate::kv::read_share;
use crate::model::{
    LedgerState, NonFungibleIdsPage, NonFungibleItem, NonFungibleVaultItem, NonFungibleVaultsPage,
    NonFungiblesPage, ResourceVaultsPage,
};

/// The request's choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NonFungiblesRequest<'a> {
    pub address: &'a str,
    /// `aggregation_level: Vault`.
    pub per_vault: bool,
    pub cursor: Option<&'a str>,
}

/// The page from the entity's non-fungible vaults, without their ids (see [`fill_ids`]).
///
/// # Errors
/// [`FungiblesError`]: a bad cursor, an address that does not encode, a count that is not a
/// whole number of ids.
pub(crate) fn non_fungibles_page(
    rows: Vec<VaultRow>,
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    request: &NonFungiblesRequest<'_>,
) -> Result<NonFungiblesPage, FungiblesError> {
    let (total_count, next, items) = resources_page(rows, request.cursor, |resource, vaults| {
        item(enc, resource, vaults, request.per_vault)
    })?;
    let next_vaults = match &next {
        Some((_, vaults)) if request.per_vault => {
            let read = vaults.iter().take(PAGE_SIZE + 1);
            read.map(|v| v.vault).collect()
        }
        _ => Vec::new(),
    };
    Ok(NonFungiblesPage {
        ledger_state,
        total_count,
        next_cursor: next.map(|(key, _)| encode_cursor(&key)),
        items,
        address: request.address.to_owned(),
        next_vaults,
    })
}

/// `POST /state/entity/page/non-fungible-vaults`: the entity's vaults of one resource, newest
/// first, 100 a page, without their ids (see [`fill_ids`]).
///
/// # Errors
/// As [`non_fungibles_page`].
pub(crate) fn non_fungible_vaults_page(
    rows: Vec<VaultRow>,
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    asked: (&NodeId, &NodeId),
    cursor: Option<&str>,
) -> Result<ResourceVaultsPage<NonFungibleVaultItem>, FungiblesError> {
    let item = |v: &VaultRow| vault_item(enc, v);
    resource_vaults_page(rows, enc, ledger_state, asked, cursor, item)
}

/// `POST /state/entity/page/non-fungible-vault/ids`: `limit` of a vault's ids from `cursor`.
///
/// The vault is looked for among `rows`, those of the entity holding it; `owner` and `resource`
/// are only echoed (the Gateway reads any vault's ids, whoever holds it and whatever resource is
/// asked). A vault not among them (unknown, or a fungible one) gets an empty page.
///
/// # Errors
/// As [`non_fungibles_page`], or the store's.
pub(crate) fn ids_page(
    store: &View<'_>,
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
            let (ids, next) = held_ids(store, vault, from, (limit, read_share(1)))?;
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
    enc: &AddressBech32Encoder,
    resource: &NodeId,
    vaults: &[VaultRow],
    per_vault: bool,
) -> Result<NonFungibleItem, FungiblesError> {
    let resource_address = encode(enc, resource)?;
    if !per_vault {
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
        .map(|v| vault_item(enc, v))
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
    enc: &AddressBech32Encoder,
    v: &VaultRow,
) -> Result<NonFungibleVaultItem, FungiblesError> {
    Ok(NonFungibleVaultItem {
        vault: v.vault,
        total_count: count(v.amount)?,
        next_cursor: None,
        items: None,
        vault_address: encode(enc, &v.vault)?,
        last_updated_at_state_version: v.last_updated,
    })
}

/// The vaults a page lists one by one: none when it gives one amount per resource.
pub(crate) fn listed_vaults(
    page: &mut NonFungiblesPage,
) -> impl Iterator<Item = &mut NonFungibleVaultItem> {
    page.items.iter_mut().flat_map(|item| match item {
        NonFungibleItem::Global { .. } => [].iter_mut(),
        NonFungibleItem::Vault { vaults, .. } => vaults.items.iter_mut(),
    })
}

/// How many parts the Gateway makes of an answer's read of ids: one per vault its query brings,
/// and it brings one past each page. So the vaults of the resource the next page starts at
/// count too, and so does the row that only tells a resource has more than a page of vaults.
pub(crate) fn id_shares(page: &NonFungiblesPage) -> usize {
    let listed = page.items.iter().map(|item| match item {
        NonFungibleItem::Global { .. } => 0,
        NonFungibleItem::Vault { vaults, .. } => {
            vaults.items.len() + usize::from(vaults.next_cursor.is_some())
        }
    });
    listed.sum::<usize>() + page.next_vaults.len()
}

/// [`id_shares`] of an answer of many entities, which counts a vault once, one of those `asked`
/// by address too, and all the rows without a vault as one.
pub(crate) fn id_shares_of_many<'a>(
    pages: impl Iterator<Item = &'a NonFungiblesPage>,
    asked: impl Iterator<Item = NodeId>,
) -> usize {
    let mut vaults: HashSet<NodeId> = asked.collect();
    let mut more = false;
    for page in pages {
        more |= page.next_vaults.len() > PAGE_SIZE;
        vaults.extend(page.next_vaults.iter().take(PAGE_SIZE));
        for item in &page.items {
            if let NonFungibleItem::Vault { vaults: listed, .. } = item {
                more |= listed.next_cursor.is_some();
                vaults.extend(listed.items.iter().map(|v| v.vault));
            }
        }
    }
    vaults.len() + usize::from(more)
}

/// Gives each vault its first page of ids, reading at most `share` entries of each (see
/// [`read_share`]).
///
/// # Errors
/// As [`held_ids`].
pub(crate) fn fill_ids<'a>(
    store: &View<'_>,
    vaults: impl Iterator<Item = &'a mut NonFungibleVaultItem>,
    share: usize,
) -> Result<(), FungiblesError> {
    for item in vaults {
        let (ids, next) = held_ids(store, &item.vault, None, (PAGE_SIZE, share))?;
        item.items = Some(ids);
        item.next_cursor = next;
    }
    Ok(())
}

/// Entries read from the store at a time while looking for held ids.
const ID_READ: usize = 256;

/// Up to `n` ids the vault holds, newest first from `from` (an `nf_order` key, inclusive),
/// written as the Gateway writes them, and the cursor of the next one if there is one. It stops
/// at `read_limit` entries, held or not; the cursor is then that of the place below the last.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn held_ids(
    store: &View<'_>,
    vault: &NodeId,
    from: Option<Vec<u8>>,
    (n, read_limit): (usize, usize),
) -> Result<(Vec<String>, Option<String>), FungiblesError> {
    let prefix = vault.as_bytes();
    let mut ids = Vec::new();
    let mut start = from;
    let mut left = read_limit;
    loop {
        let piece = left.min(ID_READ);
        let rows = store.scan_prefix_rev(Table::NfOrder, prefix, start.as_deref(), piece)?;
        let read = rows.len();
        left -= read;
        for (key, value) in rows {
            let bad = || FungiblesError::BadRow(hex::encode(&key));
            let (held, id) = decode_nf_order_value(&value).ok_or_else(bad)?;
            if held {
                if ids.len() == n {
                    let place = key.get(prefix.len()..).ok_or_else(bad)?;
                    return Ok((ids, Some(crate::paging::cursor_text(place))));
                }
                let id: NonFungibleLocalId = scrypto_decode(id).map_err(|_| bad())?;
                ids.push(id.to_string());
            }
            // Every key read, held or not: a read of only ids that left goes on below them.
            start = Some(key);
        }
        // Go on below the last key read (the scan's start is inclusive); a full read read one.
        let more = read == piece && start.as_mut().is_some_and(|last| step_back(last));
        if !more {
            return Ok((ids, None));
        }
        if left == 0 {
            let place = start.as_deref().and_then(|key| key.get(prefix.len()..));
            return Ok((ids, place.map(crate::paging::cursor_text)));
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
    let place = crate::paging::cursor_bytes(cursor)?;
    (place.len() == 12).then(|| [vault.as_bytes(), &place[..]].concat())
}

#[cfg(test)]
#[path = "non_fungibles/tests/mod.rs"]
mod tests;
