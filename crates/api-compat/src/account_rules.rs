//! `/state/account/page/resource-preferences` and `/state/account/page/authorized-depositors`:
//! an account's rules as they stood at a version, written as the Gateway writes them
//! (`AccountStateQuerier`).
//!
//! The Gateway's rules: the entries holding a value then, by their last write, newest first
//! (the later write in a transaction first; a removal takes the entry out, a write puts it
//! first again); `total_count` all of them (0 on an empty page); pages cut by an offset
//! (`OffsetCursor`, base64 of `{"o":offset}`; a cursor that is base64 but not one reads as no
//! cursor), a next cursor while entries are left. A pre-allocated account that never touched
//! the ledger has none.
//!
//! Known difference: an index seeded from a node's state dates an entry whose last write's
//! receipt it could not read by its leaf, its place among that transaction's writes by its
//! key's hash (see the seed's report), and holds no earlier writes.

use std::collections::HashSet;

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use base64::engine::{DecodePaddingMode, Engine};
use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::scrypto_decode;
use radix_common::prelude::{NodeId, ResourceAddress};
use radix_engine_interface::blueprints::account::ResourcePreference;
use radix_engine_interface::blueprints::resource::ResourceOrNonFungible;
use radixd_index_store::{Store, Table, decode_kv_entry, decode_nf_mint_order_key};
use radixd_ingest::AUTHORIZED_DEPOSITORS_PARTITION;
use serde::Serialize;

use crate::model::LedgerState;
use crate::nf_data::DataError;

/// Rows of an account's order read at a time.
const CHUNK: usize = 4096;

/// One of an account's two collections of rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rules {
    ResourcePreferences,
    AuthorizedDepositors,
}

impl Rules {
    /// The collection's order and entry tables.
    const fn tables(self) -> (Table, Table) {
        match self {
            Self::ResourcePreferences => (
                Table::ResourcePreferenceOrder,
                Table::ResourcePreferenceEntry,
            ),
            Self::AuthorizedDepositors => (
                Table::AuthorizedDepositorOrder,
                Table::AuthorizedDepositorEntry,
            ),
        }
    }

    /// The collection of a partition of the account blueprint.
    #[must_use]
    pub const fn of_partition(partition: u8) -> Self {
        if partition == AUTHORIZED_DEPOSITORS_PARTITION {
            Self::AuthorizedDepositors
        } else {
            Self::ResourcePreferences
        }
    }
}

/// An entry holding a value: its key's SBOR, its last write and its value's SBOR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub key: Vec<u8>,
    pub last_updated: u64,
    pub value: Vec<u8>,
}

/// The account's entries holding a value at `at`, by last write, newest first.
///
/// # Errors
/// The store's, or a malformed row.
pub fn rules_at(
    store: &Store,
    rules: Rules,
    account: &NodeId,
    at: u64,
) -> Result<Vec<Rule>, DataError> {
    let (order, entries) = rules.tables();
    let prefix = account.as_bytes();
    // Every row of a write at or before `at`: past any place and key of that version.
    let mut from = [prefix, &at.to_be_bytes()[..], &[0xff; 68]].concat();
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut out = Vec::new();
    let mut skip: Option<Vec<u8>> = None;
    loop {
        let rows = store.scan_prefix_rev(order, prefix, Some(&from), CHUNK)?;
        let full = rows.len() == CHUNK;
        for (row, _) in &rows {
            // A piece starts at the row the last one ended at.
            if skip.as_ref() == Some(row) {
                continue;
            }
            let (_, version, _, key) = decode_nf_mint_order_key(row).ok_or(DataError::Malformed)?;
            if !seen.insert(key.to_vec()) {
                continue;
            }
            let entry_key = [prefix, key, &version.to_be_bytes()[..]].concat();
            let entry = store
                .lookup(entries, &entry_key)?
                .ok_or(DataError::Malformed)?;
            let (value, _) = decode_kv_entry(&entry).ok_or(DataError::Malformed)?;
            if let Some(value) = value {
                out.push(Rule {
                    key: key.to_vec(),
                    last_updated: version,
                    value: value.to_vec(),
                });
            }
        }
        match rows.last() {
            Some((last, _)) if full => {
                from.clone_from(last);
                skip = Some(last.clone());
            }
            _ => return Ok(out),
        }
    }
}

/// Base64 as .NET's `Convert.FromBase64String` reads it: the standard alphabet, padded, with
/// whitespace anywhere left out and stray bits after the last byte ignored.
pub(crate) fn dotnet_base64(text: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
    );
    let compact: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
        .collect();
    LENIENT.decode(compact).ok()
}

/// The offset a cursor gives, as the Gateway reads its `OffsetCursor`
/// (`FromBase64JsonOrDefault`): 0 for no cursor, a blank one, or one whose JSON is not an
/// object with `"o"` a 32-bit number (or a string holding one); `None` when it is not base64
/// at all (the request's validator refuses it).
#[must_use]
pub fn read_offset(cursor: Option<&str>) -> Option<i32> {
    let Some(cursor) = cursor else {
        return Some(0);
    };
    let bytes = dotnet_base64(cursor)?;
    if cursor.trim().is_empty() {
        return Some(0);
    }
    let offset = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|v| match v.get("o") {
            Some(serde_json::Value::Number(n)) => n.as_i64(),
            Some(serde_json::Value::String(s)) => s.trim().parse::<i64>().ok(),
            _ => None,
        })
        .and_then(|o| i32::try_from(o).ok())
        .unwrap_or(0);
    Some(offset)
}

/// The Gateway's `OffsetCursor` for `offset`: base64 of `{"o":offset}`.
#[must_use]
pub fn offset_cursor(offset: i32) -> String {
    STANDARD.encode(format!("{{\"o\":{offset}}}"))
}

/// A page of `total` entries as the Gateway cuts it: the 1-based slice
/// `[offset + 1 : offset + limit]` of its array (Postgres: bounds outside the array are cut,
/// an empty one when they cross), the sums in 32 bits as C# adds them (wrapping). Gives the
/// items' range, the `total_count` written (0 when the page is empty: the Gateway takes it
/// from the first row read) and the next cursor while `offset + limit` is below that count.
#[must_use]
pub fn page_bounds(offset: i32, limit: i32, total: usize) -> (usize, usize, u64, Option<String>) {
    let len = i64::try_from(total).unwrap_or(i64::MAX);
    let lower = i64::from(offset.wrapping_add(1)).max(1);
    let upper = i64::from(offset.wrapping_add(limit)).min(len);
    let (start, end) = if upper < lower {
        (0, 0)
    } else {
        (
            usize::try_from(lower - 1).unwrap_or(0),
            usize::try_from(upper).unwrap_or(0),
        )
    };
    let count = if end > start { len } else { 0 };
    let next = offset.wrapping_add(limit);
    let next_cursor = (i64::from(next) < count).then(|| offset_cursor(next));
    (start, end, u64::try_from(count).unwrap_or(0), next_cursor)
}

/// `AccountResourcePreferencesResponseItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResourcePreferenceItem {
    pub resource_address: String,
    pub resource_preference_rule: &'static str,
    pub last_updated_at_state_version: u64,
}

/// `AccountAuthorizedDepositorsResponseItem`: a resource badge, or a non-fungible one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuthorizedDepositorItem {
    pub badge_type: &'static str,
    pub resource_address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub non_fungible_id: Option<String>,
    pub last_updated_at_state_version: u64,
}

fn encode(enc: &AddressBech32Encoder, address: &ResourceAddress) -> Result<String, DataError> {
    enc.encode(address.as_node_id().as_bytes())
        .map_err(|_| DataError::Malformed)
}

/// A resource preference as the Gateway writes it.
///
/// # Errors
/// [`DataError::Malformed`] for a key or value that is not a preference's.
pub fn preference_item(
    enc: &AddressBech32Encoder,
    rule: &Rule,
) -> Result<ResourcePreferenceItem, DataError> {
    let resource =
        scrypto_decode::<ResourceAddress>(&rule.key).map_err(|_| DataError::Malformed)?;
    let preference =
        scrypto_decode::<ResourcePreference>(&rule.value).map_err(|_| DataError::Malformed)?;
    Ok(ResourcePreferenceItem {
        resource_address: encode(enc, &resource)?,
        resource_preference_rule: match preference {
            ResourcePreference::Allowed => "Allowed",
            ResourcePreference::Disallowed => "Disallowed",
        },
        last_updated_at_state_version: rule.last_updated,
    })
}

/// An authorized depositor as the Gateway writes it.
///
/// # Errors
/// [`DataError::Malformed`] for a key that is not a badge.
pub fn depositor_item(
    enc: &AddressBech32Encoder,
    rule: &Rule,
) -> Result<AuthorizedDepositorItem, DataError> {
    let badge =
        scrypto_decode::<ResourceOrNonFungible>(&rule.key).map_err(|_| DataError::Malformed)?;
    Ok(match badge {
        ResourceOrNonFungible::Resource(resource) => AuthorizedDepositorItem {
            badge_type: "ResourceBadge",
            resource_address: encode(enc, &resource)?,
            non_fungible_id: None,
            last_updated_at_state_version: rule.last_updated,
        },
        ResourceOrNonFungible::NonFungible(id) => AuthorizedDepositorItem {
            badge_type: "NonFungibleBadge",
            resource_address: encode(enc, &id.resource_address())?,
            non_fungible_id: Some(id.local_id().to_string()),
            last_updated_at_state_version: rule.last_updated,
        },
    })
}

/// `StateAccountResourcePreferencesPageResponse` and
/// `StateAccountAuthorizedDepositorsPageResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountRulesPage<T> {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<T>,
    pub account_address: String,
}

/// A page of the account's rules at `state`, from `offset` (see [`read_offset`]), at most
/// `limit` items, each written by `item`. `None` for the account: a pre-allocated one that
/// never touched the ledger (no rules).
///
/// # Errors
/// The store's, a malformed row, or `item`'s.
pub fn rules_page<T>(
    store: &Store,
    (rules, account): (Rules, Option<&NodeId>),
    address: String,
    state: LedgerState,
    (offset, limit): (i32, i32),
    item: impl Fn(&Rule) -> Result<T, DataError>,
) -> Result<AccountRulesPage<T>, DataError> {
    let all = match account {
        Some(account) => rules_at(store, rules, account, state.state_version)?,
        None => Vec::new(),
    };
    let (start, end, total_count, next_cursor) = page_bounds(offset, limit, all.len());
    let items = all
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .map(item)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AccountRulesPage {
        ledger_state: state,
        total_count,
        next_cursor,
        items,
        account_address: address,
    })
}

#[cfg(test)]
#[path = "account_rules_tests.rs"]
mod tests;
