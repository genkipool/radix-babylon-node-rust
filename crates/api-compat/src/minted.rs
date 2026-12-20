//! `POST /state/non-fungible/ids`: a non-fungible resource's ids in mint order (the Gateway's
//! `NonFungibleResourceQueries.NonFungibleIds`).
//!
//! The Gateway's rules: its id definitions ordered by the version that first saw the id and
//! then by row id (the order a transaction's mints come in), those at or before the asked
//! version, burned ones included; `total_count` the resource's total minted at that version,
//! or 0 on an empty page; a next cursor when one more id follows the page.
//!
//! Mints only add rows, so any version the index has a ledger state for is read exactly.
//! Known differences: the cursor is this index's own (a Gateway cursor reads as the first page,
//! and the other way round); an index seeded from a node's state keeps the leaf's version and an
//! unknown place for an id whose minting receipt was pruned (see the seed's report).

use radix_common::data::scrypto::scrypto_decode;
use radix_common::prelude::NonFungibleLocalId;
use radix_common::types::NodeId;
use radixd_index_store::{Store, Table, decode_first_seen_order_key};

use crate::fungibles::FungiblesError;

/// Length of a cursor's key past the resource: the mint version (8) and place (4), then the id.
const CURSOR_HEAD: usize = 12;

/// The resource's count of minted ids at `version` (the count on its last mint at or before).
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn minted_count(
    store: &Store,
    resource: &NodeId,
    version: u64,
) -> Result<u64, FungiblesError> {
    // Every key of a mint at or before `version` sorts below this one.
    let after = [
        resource.as_bytes(),
        &version.saturating_add(1).to_be_bytes()[..],
    ]
    .concat();
    match store.last_at_or_before(Table::NfMintOrder, &after)? {
        Some((key, value)) if key.starts_with(resource.as_bytes()) => value
            .try_into()
            .map(u64::from_be_bytes)
            .map_err(|_| FungiblesError::BadRow(hex::encode(&key))),
        _ => Ok(0),
    }
}

/// A page of the resource's ids at `version`: (`total_count`, ids, next cursor).
///
/// # Errors
/// The store's.
pub(crate) fn minted_page(
    store: &Store,
    resource: &NodeId,
    version: u64,
    (cursor, limit): (Option<&str>, usize),
) -> Result<(u64, Vec<String>, Option<String>), FungiblesError> {
    let prefix = resource.as_bytes();
    let from = match cursor {
        None => prefix.to_vec(),
        // A cursor that is not one of this route's starts at the first page, as the Gateway
        // reads a cursor it cannot decode.
        Some(cursor) => match crate::fungibles::cursor_bytes(cursor) {
            Some(rest) if rest.len() > CURSOR_HEAD => [prefix, &rest[..]].concat(),
            _ => prefix.to_vec(),
        },
    };
    let rows = store.rows_from(Table::NfMintOrder, &from, limit.saturating_add(1))?;
    let mut ids = Vec::new();
    let mut next = None;
    for (key, _) in rows {
        let bad = || FungiblesError::BadRow(hex::encode(&key));
        let (owner, minted_at, _, id) = decode_first_seen_order_key(&key).ok_or_else(bad)?;
        if owner != resource.0 || minted_at > version {
            break;
        }
        if ids.len() == limit {
            next = key.get(prefix.len()..).map(crate::fungibles::cursor_text);
            break;
        }
        let id: NonFungibleLocalId = scrypto_decode(id).map_err(|_| bad())?;
        ids.push(id.to_string());
    }
    // As the Gateway: the total comes with the page's rows, 0 when there are none.
    let total = if ids.is_empty() {
        0
    } else {
        minted_count(store, resource, version)?
    };
    Ok((total, ids, next))
}

#[cfg(test)]
#[path = "minted_tests.rs"]
mod tests;
