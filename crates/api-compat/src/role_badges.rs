//! `/extensions/entities-by-role-requirement/{page,lookup}` from the index, as the Gateway's
//! `EntitiesByRoleRequirementQuerier` answers them: the global entities whose access rules ever
//! asked for a badge, the first to ask first. They tell no ledger state and take none: the answer
//! is always the index's top.
//!
//! Known difference: a cursor's `id` is the entity's place in its transaction, not the Gateway's
//! row number, so one API's cursor used in the other starts at the right version but may leave out
//! or repeat entities of that same version.

use std::str::FromStr;

use radix_common::prelude::{
    AddressBech32Encoder, NodeId, NonFungibleGlobalId, NonFungibleLocalId, ResourceAddress,
    scrypto_encode,
};
use radix_engine_interface::prelude::ResourceOrNonFungible;
use radixd_index_store::{
    BADGES_FROM_GENESIS, Rows, Table, View, decode_role_badge_order_key, decode_u64_value,
    first_seen_order_key,
};
use serde::Serialize;
use serde_json::Value;

use crate::nf_data::DataError;
use crate::paging::{cursor_text, dotnet_base64};

/// `EntitiesByRoleRequirementItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AskingEntity {
    pub entity_address: String,
    pub first_seen_state_version: u64,
}

/// `EntitiesByRoleRequirementPageResponse`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct AskingPage {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub entities: Vec<AskingEntity>,
}

/// Where a page starts: a version, and a place in its transaction.
pub(crate) type Start = (u64, u32);

/// The Gateway's `IdBoundaryCoursor`, read as its `FromBase64JsonOrDefault` does: the beginning
/// for no cursor and for one that is not base64 of a JSON object with whole numbers (or strings
/// holding them) in `sv` and `id`, whatever their case, each 0 when absent.
pub(crate) fn read_start(cursor: Option<&str>) -> Start {
    let read = || {
        let bytes = dotnet_base64(cursor?)?;
        let json: Value = serde_json::from_slice(&bytes).ok()?;
        let fields = json.as_object()?;
        let whole = |name: &str| {
            let exact = fields.get(name);
            let value = exact.or_else(|| {
                let mut any = fields.iter();
                any.find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v)
            });
            value.map_or(Some(0), whole_number)
        };
        Some((whole("sv")?, whole("id")?))
    };
    let (version, place) = read().unwrap_or_default();
    match u64::try_from(version) {
        // Before every version: whatever the place, the beginning.
        Err(_) => (0, 0),
        Ok(version) => match u32::try_from(place.max(0)) {
            Ok(place) => (version, place),
            // Past every place of that version.
            Err(_) => (version.saturating_add(1), 0),
        },
    }
}

/// A JSON value as Newtonsoft reads an `Int64`: a number without decimals (`2.0` is one), or a
/// string holding one.
fn whole_number(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| {
            let decimal = n.as_f64().filter(|f| f.fract() == 0.0)?;
            format!("{decimal:.0}").parse().ok()
        }),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// The badge a request names: a resource, or one of its ids. `None` when it can be no badge (an
/// entity that is no resource, or a text that is not an id as the Gateway writes it): nothing asks
/// for it.
pub(crate) fn asked_badge(resource: &NodeId, id: Option<&str>) -> Option<ResourceOrNonFungible> {
    let resource = ResourceAddress::try_from(resource.as_bytes()).ok()?;
    let Some(id) = id else {
        return Some(ResourceOrNonFungible::Resource(resource));
    };
    let local = NonFungibleLocalId::from_str(id).ok()?;
    (local.to_string() == id).then(|| {
        let global = NonFungibleGlobalId::new(resource, local);
        ResourceOrNonFungible::NonFungible(global)
    })
}

/// Whether the index holds every entity that ever asked for a badge.
///
/// # Errors
/// The store's.
pub(crate) fn badges_known(store: &View<'_>) -> Result<bool, DataError> {
    let mark = store.lookup(Table::Checkpoint, BADGES_FROM_GENESIS)?;
    Ok(mark.is_some())
}

/// At most `limit` of the entities that asked for `badge`, from `start`. As the Gateway, the total
/// is 0 when nothing is left from `start`. `limit` is `None` for the Gateway's empty page (a
/// negative one).
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn asking_page(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    badge: Option<&ResourceOrNonFungible>,
    (start, limit): (Start, Option<usize>),
) -> Result<AskingPage, DataError> {
    let (Some(badge), Some(limit)) = (badge, limit) else {
        return Ok(AskingPage::default());
    };
    let badge = scrypto_encode(badge).map_err(|_| DataError::Malformed)?;
    let from = first_seen_order_key(&badge, start.0, start.1, &[]);
    let mut page = AskingPage::default();
    for (row, _) in store.rows_from(Table::RoleBadgeOrder, &from, limit.saturating_add(1))? {
        if !row.starts_with(&badge) {
            break;
        }
        let (_, version, place, entity) =
            decode_role_badge_order_key(&row).ok_or(DataError::Malformed)?;
        if page.entities.len() == limit {
            page.next_cursor = Some(cursor_text(&start_json(version, place)));
            break;
        }
        page.entities.push(AskingEntity {
            entity_address: enc.encode(&entity).map_err(|_| DataError::Malformed)?,
            first_seen_state_version: version,
        });
    }
    if page.entities.is_empty() && page.next_cursor.is_none() {
        return Ok(page);
    }
    let last = store.scan_prefix_rev(Table::RoleBadgeOrder, &badge, None, 1)?;
    page.total_count = last
        .first()
        .and_then(|(_, count)| decode_u64_value(count))
        .ok_or(DataError::Malformed)?;
    Ok(page)
}

/// A cursor's JSON, a field that is 0 left out as the Gateway does.
fn start_json(version: u64, place: u32) -> Vec<u8> {
    if place == 0 {
        format!("{{\"sv\":{version}}}").into_bytes()
    } else {
        format!("{{\"sv\":{version},\"id\":{place}}}").into_bytes()
    }
}

#[cfg(test)]
#[path = "role_badges_tests.rs"]
mod tests;
