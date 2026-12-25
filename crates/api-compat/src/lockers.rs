//! Account lockers read as the Gateway's `AccountLockerQuerier` reads them.
//!
//! - `/state/account-lockers/touched-at`: for each (locker, account) asked, whose entry was
//!   defined at or before the version, its last touch at or before it; an entry with no touch
//!   by then is left out.
//! - `/state/account-locker/page/vaults`: the entry's vault definitions at or before the
//!   version, newest first by (version, id), cut at the cursor's bound (inclusive), each with
//!   its vault's balance then and the version that balance was written at.
//!
//! The Gateway's ids are its database's sequence; radixd's is the definition's place among its
//! transaction's writes to lockers' vaults. Both keep the order within an entry, so the pages
//! hold the same items, but the cursor's text differs.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use radix_common::crypto::hash;
use radix_common::math::{Decimal, I192};
use radix_common::prelude::NodeId;
use radixd_index_store::{
    Rows, StoreError, Table, View, decode_locker_entry, decode_locker_vault_key,
    decode_locker_vault_value, decode_vault_balance, locker_vault_key,
};
use serde::Serialize;
use serde_json::Value;

use crate::nf_data::DataError;

use crate::model::LedgerState;
use crate::paging::dotnet_base64;

/// A locker entry's key: locker ‖ account, as the indexer writes it.
pub(crate) use radixd_indexer::locker_pair as pair;

/// Whether the entry was defined (its account's first claim) at or before `version`.
///
/// # Errors
/// The store's.
pub(crate) fn entry_defined(
    store: &View<'_>,
    pair: &[u8],
    version: u64,
) -> Result<bool, DataError> {
    Ok(entry_defined_at(store, pair)?.is_some_and(|defined| defined <= version))
}

/// The version that defined the entry (its account's first claim), if the index holds it.
///
/// # Errors
/// The store's.
pub(crate) fn entry_defined_at(store: &View<'_>, pair: &[u8]) -> Result<Option<u64>, DataError> {
    store
        .lookup(Table::LockerEntry, pair)?
        .map(|row| decode_locker_entry(&row).ok_or(DataError::Malformed))
        .transpose()
        .map(|entry| entry.map(|(defined, _)| defined))
}

/// Where the Gateway's `account_locker_entry_definition` rows stand, which `touched-at` reads
/// without an `ORDER BY` (in practice the table's insertion order): by the defining version,
/// then, within one transaction, as the node lists the claims: by locker, then by the claim's
/// key in the node's database (the hash prefix of the SBOR-encoded account reference).
#[must_use]
pub(crate) fn definition_order(
    defined: u64,
    locker: &NodeId,
    account: &NodeId,
) -> (u64, NodeId, [u8; 32]) {
    let key = [&[0x5c, 0x80][..], account.as_bytes()].concat();
    (defined, *locker, hash(key).0)
}

/// The entry's last touch at or before `version`.
///
/// # Errors
/// The store's.
pub(crate) fn last_touch(
    store: &View<'_>,
    pair: &[u8],
    version: u64,
) -> Result<Option<u64>, StoreError> {
    Ok(store
        .last_versioned(Table::LockerTouch, pair, version)?
        .map(|(touched, _)| touched))
}

/// One vault definition of an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VaultDefinition {
    pub version: u64,
    pub place: u32,
    pub resource: NodeId,
    pub vault: NodeId,
}

/// The cursor's bound: (state version, id), each `i64::MAX` when not given.
pub(crate) type Bound = (i64, i64);

/// The entry's vault definitions at or before `version` and at or below `bound`, newest first,
/// at most `take`.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn definitions(
    store: &View<'_>,
    pair: &[u8],
    version: u64,
    bound: Bound,
    take: usize,
) -> Result<Vec<VaultDefinition>, DataError> {
    // The greatest (version, place) both allow. A cursor made by hand may name a place no
    // definition has: below zero, or past any.
    let top = i64::try_from(version).unwrap_or(i64::MAX);
    let (last, place) = (top, i64::MAX).min(bound);
    let from = match (u64::try_from(last), u32::try_from(place)) {
        (Ok(last), Ok(place)) => locker_vault_key(pair, last, place),
        (Ok(last), Err(_)) if place.is_positive() => locker_vault_key(pair, last, u32::MAX),
        (Ok(last @ 1..), Err(_)) => locker_vault_key(pair, last - 1, u32::MAX),
        _ => return Ok(Vec::new()),
    };
    store
        .scan_prefix_rev(Table::LockerVault, pair, Some(&from), take)?
        .into_iter()
        .map(|(k, v)| {
            let (_, version, place) = decode_locker_vault_key(&k)?;
            let (resource, vault) = decode_locker_vault_value(&v)?;
            Some(VaultDefinition {
                version,
                place,
                resource: NodeId(resource),
                vault: NodeId(vault),
            })
        })
        .collect::<Option<_>>()
        .ok_or(DataError::Malformed)
}

/// A vault's balance at `at` and the version it was written at: its current balance when
/// written at or before `at` (it is the last), else its balance history; `None` when the
/// index cannot tell.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn balance_at(
    store: &View<'_>,
    vault: &NodeId,
    at: u64,
) -> Result<Option<(Decimal, u64)>, DataError> {
    let decimal = |attos: [u8; 24]| Decimal::from_attos(I192::from_le_bytes(&attos));
    if let Some(row) = store.lookup(Table::VaultBalance, vault.as_bytes())? {
        let (attos, written) = decode_vault_balance(&row).ok_or(DataError::Malformed)?;
        if written <= at {
            return Ok(Some((decimal(attos), written)));
        }
    }
    let Some((written, balance)) =
        store.last_versioned(Table::VaultHistory, vault.as_bytes(), at)?
    else {
        return Ok(None);
    };
    // A deleted vault has no balance then.
    if balance.is_empty() {
        return Ok(None);
    }
    let attos = balance.as_slice().try_into();
    let attos = attos.map_err(|_| DataError::Malformed)?;
    Ok(Some((decimal(attos), written)))
}

/// The bound a cursor gives, as `StateAccountLockerAccountResourcesCursor.FromCursorString`
/// reads it (`FromBase64JsonOrDefault`): none for no cursor, a blank one, or one whose JSON
/// does not read as `{"sv": long?, "id": long?}`; `None` when it is not base64 at all (the
/// request's validator refuses it).
#[must_use]
pub(crate) fn read_bound(cursor: Option<&str>) -> Option<Bound> {
    const OPEN: Bound = (i64::MAX, i64::MAX);
    let Some(cursor) = cursor else {
        return Some(OPEN);
    };
    let bytes = dotnet_base64(cursor)?;
    let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(&bytes) else {
        return Some(OPEN);
    };
    let read = |name: &str| -> Result<i64, ()> {
        match fields.get(name) {
            None | Some(Value::Null) => Ok(i64::MAX),
            Some(Value::Number(n)) => n
                .as_i64()
                .or_else(|| n.as_f64().and_then(round_to_long))
                .ok_or(()),
            Some(Value::String(s)) => s.trim().parse::<i64>().map_err(|_| ()),
            Some(_) => Err(()),
        }
    };
    Some(match (read("sv"), read("id")) {
        (Ok(sv), Ok(id)) => (sv, id),
        _ => OPEN,
    })
}

/// `Convert.ToInt64(double)`: to the nearest, halves to even; `None` out of range.
fn round_to_long(x: f64) -> Option<i64> {
    let r = x.round_ties_even();
    // i64's bounds as exact doubles: -2^63 is i64::MIN, and 2^63 is one past i64::MAX. NaN fails both.
    const LOWEST: f64 = -9_223_372_036_854_775_808.0;
    const PAST_HIGHEST: f64 = 9_223_372_036_854_775_808.0;
    let in_range = (LOWEST..PAST_HIGHEST).contains(&r);
    #[allow(clippy::cast_possible_truncation, reason = "checked in range")]
    in_range.then_some(r as i64)
}

/// The cursor after a page whose next item is `next`: base64 of `{"sv":…,"id":…}`, as the
/// Gateway writes its `StateAccountLockerAccountResourcesCursor`.
#[must_use]
pub(crate) fn bound_cursor(next: &VaultDefinition) -> String {
    STANDARD.encode(format!("{{\"sv\":{},\"id\":{}}}", next.version, next.place))
}

/// `AccountLockerVaultCollectionItem`: fungible (an amount) or non-fungible (a count).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub(crate) enum VaultItem {
    Fungible {
        amount: String,
        resource_address: String,
        vault_address: String,
        last_updated_at_state_version: u64,
    },
    NonFungible {
        total_count: i64,
        resource_address: String,
        vault_address: String,
        last_updated_at_state_version: u64,
    },
}

/// `StateAccountLockerPageVaultsResponse` (its `total_count` is never set: left out).
#[derive(Debug, Clone, Serialize)]
pub(crate) struct VaultsPage {
    pub ledger_state: LedgerState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<VaultItem>,
    pub locker_address: String,
    pub account_address: String,
}

/// `StateAccountLockersTouchedAtResponseItem`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct TouchedAtItem {
    pub locker_address: String,
    pub account_address: String,
    pub last_touched_at_state_version: u64,
}

/// `StateAccountLockersTouchedAtResponse`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct TouchedAtPage {
    pub ledger_state: LedgerState,
    pub items: Vec<TouchedAtItem>,
}

#[cfg(test)]
#[path = "lockers_tests.rs"]
mod tests;
