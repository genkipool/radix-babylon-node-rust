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

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::{scrypto_decode, scrypto_encode};
use radix_common::prelude::{NodeId, ResourceAddress};
use radix_engine_interface::blueprints::account::{DefaultDepositRule, ResourcePreference};
use radix_engine_interface::blueprints::resource::ResourceOrNonFungible;
use radixd_index_store::{
    Rows, View, decode_first_seen, decode_first_seen_order_key, decode_kv_entry,
    first_seen_order_key, map_entry_key, node_entry_key,
};
use radixd_indexer::{AUTHORIZED_DEPOSITORS_MAP, MapTables, RESOURCE_PREFERENCES_MAP};
use serde::Serialize;

use crate::model::LedgerState;
use crate::nf_data::DataError;
use crate::paging::page_bounds;
use crate::substates::field;

/// Rows of an account's order read at a time.
const CHUNK: usize = 4096;

/// One of an account's two collections of rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rules {
    ResourcePreferences,
    AuthorizedDepositors,
}

impl Rules {
    /// The collection's tables.
    const fn map(self) -> &'static MapTables {
        match self {
            Self::ResourcePreferences => &RESOURCE_PREFERENCES_MAP,
            Self::AuthorizedDepositors => &AUTHORIZED_DEPOSITORS_MAP,
        }
    }
}

/// An entry holding a value: its key's SBOR, its last write and its value's SBOR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rule {
    pub key: Vec<u8>,
    pub last_updated: u64,
    pub value: Vec<u8>,
}

/// The account's entries holding a value at `at`, by last write, newest first.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn rules_at(
    store: &View<'_>,
    rules: Rules,
    account: &NodeId,
    at: u64,
) -> Result<Vec<Rule>, DataError> {
    let MapTables {
        order,
        entry: entries,
        ..
    } = *rules.map();
    let prefix = account.as_bytes();
    // Every row of a write at or before `at`: past any place and key of that version.
    let mut from = first_seen_order_key(prefix, at, u32::MAX, &[0xff; 64]);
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
            let (_, version, _, key) =
                decode_first_seen_order_key(row).ok_or(DataError::Malformed)?;
            if !seen.insert(key.to_vec()) {
                continue;
            }
            let entry_key = map_entry_key(prefix, key, version);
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

/// The value `account` holds now for `key` (its SBOR) in one of its collections: `None` where
/// it holds none, or no longer does.
fn rule_now(
    store: &View<'_>,
    rules: Rules,
    account: &NodeId,
    key: &[u8],
) -> Result<Option<Vec<u8>>, DataError> {
    let map = rules.map();
    let Some(last) = store.lookup(map.key, &node_entry_key(account.as_bytes(), key))? else {
        return Ok(None);
    };
    let (version, _) = decode_first_seen(&last).ok_or(DataError::Malformed)?;
    let entry = store
        .lookup(map.entry, &map_entry_key(account.as_bytes(), key, version))?
        .ok_or(DataError::Malformed)?;
    let (value, _) = decode_kv_entry(&entry).ok_or(DataError::Malformed)?;
    Ok(value.map(<[u8]>::to_vec))
}

/// `account`'s own rule for `resource` now, if it has one.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn preference_now(
    store: &View<'_>,
    account: &NodeId,
    resource: ResourceAddress,
) -> Result<Option<ResourcePreference>, DataError> {
    let key = scrypto_encode(&resource).map_err(|_| DataError::Malformed)?;
    rule_now(store, Rules::ResourcePreferences, account, &key)?
        .map(|value| scrypto_decode(&value).map_err(|_| DataError::Malformed))
        .transpose()
}

/// Whether `badge` is one of `account`'s authorized depositors now.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn is_depositor_now(
    store: &View<'_>,
    account: &NodeId,
    badge: &ResourceOrNonFungible,
) -> Result<bool, DataError> {
    let key = scrypto_encode(badge).map_err(|_| DataError::Malformed)?;
    Ok(rule_now(store, Rules::AuthorizedDepositors, account, &key)?.is_some())
}

/// The default deposit rule in an account's own substate (`AccountSubstate`, its one field).
///
/// # Errors
/// [`DataError::Malformed`] for a substate that is not an account's.
pub(crate) fn default_rule(substate: &[u8]) -> Result<DefaultDepositRule, DataError> {
    let (rule,) = field(substate).ok_or(DataError::Malformed)?;
    Ok(rule)
}

/// `AccountDefaultDepositRule`.
pub(crate) const fn default_rule_name(rule: DefaultDepositRule) -> &'static str {
    match rule {
        DefaultDepositRule::Accept => "Accept",
        DefaultDepositRule::Reject => "Reject",
        DefaultDepositRule::AllowExisting => "AllowExisting",
    }
}

/// `AccountResourcePreferenceRule`.
pub(crate) const fn preference_name(preference: ResourcePreference) -> &'static str {
    match preference {
        ResourcePreference::Allowed => "Allowed",
        ResourcePreference::Disallowed => "Disallowed",
    }
}

/// `AccountResourcePreferencesResponseItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ResourcePreferenceItem {
    pub resource_address: String,
    pub resource_preference_rule: &'static str,
    pub last_updated_at_state_version: u64,
}

/// `AccountAuthorizedDepositorsResponseItem`: a resource badge, or a non-fungible one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AuthorizedDepositorItem {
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
pub(crate) fn preference_item(
    enc: &AddressBech32Encoder,
    rule: &Rule,
) -> Result<ResourcePreferenceItem, DataError> {
    let resource =
        scrypto_decode::<ResourceAddress>(&rule.key).map_err(|_| DataError::Malformed)?;
    let preference =
        scrypto_decode::<ResourcePreference>(&rule.value).map_err(|_| DataError::Malformed)?;
    Ok(ResourcePreferenceItem {
        resource_address: encode(enc, &resource)?,
        resource_preference_rule: preference_name(preference),
        last_updated_at_state_version: rule.last_updated,
    })
}

/// An authorized depositor as the Gateway writes it.
///
/// # Errors
/// [`DataError::Malformed`] for a key that is not a badge.
pub(crate) fn depositor_item(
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
pub(crate) struct AccountRulesPage<T> {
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
pub(crate) fn rules_page<T>(
    store: &View<'_>,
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
