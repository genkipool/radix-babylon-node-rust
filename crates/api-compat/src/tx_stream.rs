//! Which transactions `/stream/transactions` answers with: the versions that carry every marker
//! a request's filters ask for, crossed from the index's `tx_marker` rows.
//!
//! Each marker's versions are a sorted list, so the lists are crossed by leaps: every list is
//! asked for its version nearest to the candidate, and the farthest answer is the next one. What
//! a page costs follows the shortest list, not the longest.

use radix_common::types::NodeId;
use radixd_index_store::{Marker, Rows, Seeker, StoreError, Table, VaultEvent};
use radixd_manifest::ManifestClass;
use serde_json::Value;

use crate::paging::{cursor_text, dotnet_base64};

/// What a request looks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Search {
    /// Groups of markers: a transaction has at least one of each group. None: every version.
    pub(crate) all: Vec<Vec<Marker>>,
    /// Markers it has none of.
    pub(crate) none: Vec<Marker>,
}

/// The filters that name one marker for each of their addresses.
const BY_ADDRESS: [(&str, ByAddress); 8] = [
    (
        "manifest_accounts_deposited_into_filter",
        Marker::DepositedInto,
    ),
    (
        "manifest_accounts_withdrawn_from_filter",
        Marker::WithdrawnFrom,
    ),
    ("manifest_badges_presented_filter", Marker::Badge),
    ("manifest_resources_filter", Marker::Resource),
    (
        "accounts_with_manifest_owner_method_calls",
        Marker::OwnerCall,
    ),
    ("affected_global_entities_filter", Marker::Affected),
    ("event_global_emitters_filter", Marker::Emitter),
    ("balance_change_resources_filter", Marker::BalanceChange),
];
type ByAddress = fn([u8; NodeId::LENGTH]) -> Marker;

/// How many of [`BY_ADDRESS`], from the first, only a user's transaction can match.
const OF_MANIFESTS: usize = 5;

/// The API's classes, by their names in it.
const CLASSES: [(&str, ManifestClass); 8] = [
    ("General", ManifestClass::General),
    ("Transfer", ManifestClass::Transfer),
    ("PoolContribution", ManifestClass::PoolContribution),
    ("PoolRedemption", ManifestClass::PoolRedemption),
    ("ValidatorStake", ManifestClass::ValidatorStake),
    ("ValidatorUnstake", ManifestClass::ValidatorUnstake),
    ("ValidatorClaim", ManifestClass::ValidatorClaim),
    (
        "AccountDepositSettingsUpdate",
        ManifestClass::AccountDepositSettingsUpdate,
    ),
];

impl Search {
    /// What a checked request (see [`crate::shapes`]) looks for; `None` when it names an entity
    /// that `entity` does not know, which no transaction matches.
    ///
    /// Every filter must hold, each address of a list too. Without `kind_filter` only users'
    /// transactions are looked for, but `events_filter` lets epoch changes in as well: so does
    /// the Gateway, which takes any filter of events for one that only a user's can match.
    ///
    /// # Errors
    /// `entity`'s.
    pub(crate) fn of<E>(
        request: &Value,
        mut entity: impl FnMut(&str) -> Result<Option<NodeId>, E>,
    ) -> Result<Option<Self>, E> {
        let mut search = Self::default();
        let mut users_only = false;
        for (n, (field, marker)) in BY_ADDRESS.into_iter().enumerate() {
            for address in items(request, field) {
                let Some(node) = entity(address.as_str().unwrap_or_default())? else {
                    return Ok(None);
                };
                users_only |= n < OF_MANIFESTS;
                search.all.push(vec![marker(node.0)]);
            }
        }
        for filter in items(request, "events_filter") {
            users_only = true;
            let mut named = |field: &str| match filter.get(field).and_then(Value::as_str) {
                None => Ok(Some(None)),
                Some(address) => entity(address).map(|node| node.map(|node| Some(node.0))),
            };
            let (Some(emitter), Some(resource)) =
                (named("emitter_address")?, named("resource_address")?)
            else {
                return Ok(None);
            };
            let event = if filter["event"] == "Deposit" {
                VaultEvent::Deposit
            } else {
                VaultEvent::Withdrawal
            };
            search.all.push(vec![Marker::VaultEvent {
                event,
                emitter,
                resource,
            }]);
        }
        let class = &request["manifest_class_filter"];
        if let Some((_, of)) = CLASSES.iter().find(|(name, _)| class["class"] == *name) {
            users_only = true;
            let only_first = class["match_only_most_specific"].as_bool() == Some(true);
            search.all.push(vec![if only_first {
                Marker::MostSpecificClass(of.code())
            } else {
                Marker::Class(of.code())
            }]);
        }
        for address in items(request, "accounts_without_manifest_owner_method_calls") {
            let Some(node) = entity(address.as_str().unwrap_or_default())? else {
                return Ok(None);
            };
            search.none.push(Marker::OwnerCall(node.0));
        }
        match request["kind_filter"].as_i64() {
            Some(2) => search.all.push(vec![Marker::EpochChange]),
            // The Gateway looks for what lacks a call among the transactions it marks: not
            // among rounds.
            Some(3) if search.all.is_empty() && !search.none.is_empty() => {
                search
                    .all
                    .push(vec![Marker::User, Marker::EpochChange, Marker::System]);
            }
            Some(3) => {}
            _ if users_only => {}
            _ => search.all.push(vec![Marker::User]),
        }
        match request["transaction_status_filter"].as_i64() {
            Some(1) => search.none.push(Marker::Failed),
            Some(2) => search.all.push(vec![Marker::Failed]),
            _ => {}
        }
        Ok(Some(search))
    }
}

fn items<'v>(request: &'v Value, field: &str) -> impl Iterator<Item = &'v Value> {
    request[field].as_array().into_iter().flatten()
}

/// The version a cursor starts its page at, as the Gateway reads it: `None` for no cursor, a
/// blank one, or one whose JSON holds no number under `v` (a fraction is rounded).
pub(crate) fn cursor_version(cursor: Option<&str>) -> Option<i64> {
    let bytes = dotnet_base64(cursor?)?;
    match serde_json::from_slice::<Value>(&bytes).ok()?.get("v")? {
        Value::Number(n) => n.as_i64().or_else(|| rounded(n.as_f64()?)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// To the nearest whole number, a half to the even one, as .NET's `Convert.ToInt64`.
fn rounded(number: f64) -> Option<i64> {
    format!("{:.0}", number.round_ties_even()).parse().ok()
}

/// The cursor of the page that starts at `version`: base64 of `{"v":version}`.
pub(crate) fn cursor_of(version: u64) -> String {
    cursor_text(format!("{{\"v\":{version}}}").as_bytes())
}

/// Where a request looks, and how much of it a page takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    /// The lowest version, included.
    pub(crate) from: u64,
    /// The highest version, included.
    pub(crate) to: u64,
    /// From the lowest up, or from the highest down.
    pub(crate) ascending: bool,
    pub(crate) limit: usize,
}

/// A page of versions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) versions: Vec<u64>,
    /// Where the next page starts, if there may be one.
    pub(crate) next: Option<u64>,
}

/// Reads one marker's versions, counting the rows read.
struct List<'a> {
    rows: Seeker<'a>,
    marker: Marker,
}

/// The page of `span` that `search` finds. One that has read `most` rows ends there, full or
/// not, and says where the next one goes on: two long lists that seldom meet have no other
/// bound.
///
/// # Errors
/// The store's.
pub(crate) fn find_page(
    store: &impl Rows,
    search: &Search,
    span: Span,
    most: u64,
) -> Result<Found, StoreError> {
    let list = |marker: &Marker| List {
        rows: store.seeker(Table::TxMarker),
        marker: *marker,
    };
    let mut groups: Vec<Vec<List<'_>>> = search
        .all
        .iter()
        .map(|group| group.iter().map(list).collect())
        .collect();
    let mut none: Vec<List<'_>> = search.none.iter().map(list).collect();
    let mut left = most;
    let mut read = |list: &mut List<'_>, at: u64| {
        left = left.saturating_sub(1);
        Ok::<_, StoreError>((
            list.rows.marked(list.marker, at, span.ascending)?,
            left == 0,
        ))
    };
    let within = |version: &u64| (span.from..=span.to).contains(version);
    let step = |version: u64| {
        if span.ascending {
            version.checked_add(1)
        } else {
            version.checked_sub(1)
        }
    };
    let farthest = |a: u64, b: u64| if span.ascending { a.max(b) } else { a.min(b) };
    let nearest = |a: u64, b: u64| if span.ascending { a.min(b) } else { a.max(b) };

    let mut found = Found::default();
    let mut at = Some(if span.ascending { span.from } else { span.to });
    let mut spent = false;
    'versions: while let Some(candidate) = at.filter(within) {
        if spent {
            found.next = Some(candidate);
            break;
        }
        let mut reached = candidate;
        for group in &mut groups {
            let mut of_group = None;
            for list in group {
                let (version, last) = read(list, reached)?;
                spent |= last;
                if let Some(version) = version {
                    of_group = Some(of_group.map_or(version, |v| nearest(v, version)));
                }
            }
            let Some(version) = of_group else {
                break 'versions;
            };
            reached = farthest(reached, version);
        }
        if reached != candidate {
            at = Some(reached);
            continue;
        }
        at = step(candidate);
        for list in &mut none {
            let (version, last) = read(list, candidate)?;
            spent |= last;
            if version == Some(candidate) {
                continue 'versions;
            }
        }
        if found.versions.len() == span.limit {
            found.next = Some(candidate);
            break;
        }
        found.versions.push(candidate);
    }
    Ok(found)
}

#[cfg(test)]
#[path = "tx_stream_tests.rs"]
mod tests;
