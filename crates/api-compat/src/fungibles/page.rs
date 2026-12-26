//! Building a page from an entity's vault rows: ordering, slicing and the cursors.

use super::*;
use crate::paging::{cursor_bytes, cursor_text};

/// A resource's or a vault's place in the order, newest first: (first seen, node id).
pub(crate) type OrderKey = ((u64, u32), NodeId);

/// A resource's place and its vaults, newest first.
pub(crate) type Resource = (OrderKey, Vec<VaultRow>);

/// The entity's resources newest first by (first seen, resource), each with its vaults newest
/// first: a resource is first seen with its first vault.
pub(crate) fn by_resource(rows: Vec<VaultRow>) -> Vec<Resource> {
    let mut grouped: BTreeMap<NodeId, Vec<VaultRow>> = BTreeMap::new();
    for row in rows {
        grouped.entry(row.resource).or_default().push(row);
    }
    let mut resources: Vec<Resource> = grouped
        .into_iter()
        .filter_map(|(resource, mut vaults)| {
            vaults.sort_by_key(|v| std::cmp::Reverse((v.created, v.vault)));
            let first_seen = vaults.iter().map(|v| v.created).min()?;
            Some(((first_seen, resource), vaults))
        })
        .collect();
    resources.sort_by_key(|r| std::cmp::Reverse(r.0));
    resources
}

/// Where a page starts: the first resource at or after the cursor's (newest first).
pub(crate) fn start_of<T>(resources: &[(OrderKey, T)], cursor: Option<&str>) -> usize {
    match cursor {
        None => 0,
        // A cursor that is not one of this route's starts at the first page, as the Gateway
        // reads a cursor it cannot decode.
        Some(cursor) => decode_cursor(cursor).map_or(0, |boundary| {
            resources.partition_point(|(key, _)| *key > boundary)
        }),
    }
}

/// One page of the entity's resources, newest first: their count, the resource the next page
/// starts at with its vaults, and what `item` makes of each resource and its vaults.
pub(crate) fn resources_page<T>(
    rows: Vec<VaultRow>,
    cursor: Option<&str>,
    item: impl Fn(&NodeId, &[VaultRow]) -> Result<T, FungiblesError>,
) -> Result<(u64, Option<Resource>, Vec<T>), FungiblesError> {
    let mut resources = by_resource(rows);
    let total_count = resources.len() as u64;
    let from = start_of(&resources, cursor);
    let rest = resources.get(from..).unwrap_or_default();
    let items = rest
        .iter()
        .take(PAGE_SIZE)
        .map(|((_, resource), vaults)| item(resource, vaults))
        .collect::<Result<_, _>>()?;
    let next = from + PAGE_SIZE;
    let next = (next < resources.len()).then(|| resources.swap_remove(next));
    Ok((total_count, next, items))
}

/// The answer from the entity's vaults.
///
/// # Errors
/// [`FungiblesError::Encode`] or [`FungiblesError::Overflow`].
pub fn page_from_rows(
    rows: Vec<VaultRow>,
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    request: &FungiblesRequest<'_>,
) -> Result<FungiblesPage, FungiblesError> {
    let (total_count, next, items) = resources_page(rows, request.cursor, |resource, vaults| {
        item(enc, resource, vaults, request.per_vault)
    })?;
    Ok(FungiblesPage {
        ledger_state,
        total_count,
        next_cursor: next.map(|(key, _)| encode_cursor(&key)),
        items,
        address: request.address.to_owned(),
    })
}

fn item(
    enc: &AddressBech32Encoder,
    resource: &NodeId,
    vaults: &[VaultRow],
    per_vault: bool,
) -> Result<FungibleItem, FungiblesError> {
    let resource_address = encode(enc, resource)?;
    if per_vault {
        let next_cursor = vaults
            .get(PAGE_SIZE)
            .map(|v| encode_cursor(&(v.created, v.vault)));
        let items = vaults
            .iter()
            .take(PAGE_SIZE)
            .map(|v| vault_item(enc, v))
            .collect::<Result<_, FungiblesError>>()?;
        return Ok(FungibleItem::Vault {
            resource_address,
            vaults: VaultsPage {
                total_count: vaults.len() as u64,
                next_cursor,
                items,
            },
        });
    }
    let mut amount = Decimal::ZERO;
    for v in vaults {
        amount = amount
            .checked_add(v.amount)
            .ok_or(FungiblesError::Overflow)?;
    }
    Ok(FungibleItem::Global {
        resource_address,
        amount: amount.to_string(),
        last_updated_at_state_version: vaults.iter().map(|v| v.last_updated).max().unwrap_or(0),
    })
}

/// `POST /state/entity/page/fungible-vaults`: one resource's vaults of an entity, newest first
/// as on the fungibles page, 100 a page from `cursor` (a vault cursor either route gave). The
/// Gateway echoes both addresses in their canonical form.
///
/// # Errors
/// [`FungiblesError::Encode`].
pub fn vaults_page_from_rows(
    rows: Vec<VaultRow>,
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    (owner, resource): (&NodeId, &NodeId),
    cursor: Option<&str>,
) -> Result<ResourceVaultsPage<VaultItem>, FungiblesError> {
    let item = |v: &VaultRow| vault_item(enc, v);
    resource_vaults_page(rows, enc, ledger_state, (owner, resource), cursor, item)
}

/// A page of the entity's vaults of one resource, each written by `item` (see
/// [`vaults_page_from_rows`]).
///
/// # Errors
/// [`FungiblesError::Encode`], or `item`'s.
pub(crate) fn resource_vaults_page<T>(
    rows: Vec<VaultRow>,
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    (owner, resource): (&NodeId, &NodeId),
    cursor: Option<&str>,
    item: impl Fn(&VaultRow) -> Result<T, FungiblesError>,
) -> Result<ResourceVaultsPage<T>, FungiblesError> {
    let (total_count, page, next_cursor) = resource_vaults(rows, resource, cursor);
    Ok(ResourceVaultsPage {
        ledger_state,
        total_count,
        next_cursor,
        items: page.iter().map(item).collect::<Result<_, _>>()?,
        address: encode(enc, owner)?,
        resource_address: encode(enc, resource)?,
    })
}

/// One resource's vaults among `rows`, newest first: their count, the page from `cursor` and
/// the next page's cursor.
fn resource_vaults(
    rows: Vec<VaultRow>,
    resource: &NodeId,
    cursor: Option<&str>,
) -> (u64, Vec<VaultRow>, Option<String>) {
    let mut vaults: Vec<VaultRow> = rows
        .into_iter()
        .filter(|r| r.resource == *resource)
        .collect();
    vaults.sort_by_key(|v| std::cmp::Reverse((v.created, v.vault)));
    let total_count = vaults.len() as u64;
    let from = match cursor {
        None => 0,
        Some(cursor) => decode_cursor(cursor).map_or(0, |boundary| {
            vaults.partition_point(|v| (v.created, v.vault) > boundary)
        }),
    };
    let mut page: Vec<VaultRow> = vaults.into_iter().skip(from).take(PAGE_SIZE + 1).collect();
    let next_cursor = page
        .get(PAGE_SIZE)
        .map(|v| encode_cursor(&(v.created, v.vault)));
    page.truncate(PAGE_SIZE);
    (total_count, page, next_cursor)
}

fn vault_item(enc: &AddressBech32Encoder, v: &VaultRow) -> Result<VaultItem, FungiblesError> {
    Ok(VaultItem {
        vault_address: encode(enc, &v.vault)?,
        amount: v.amount.to_string(),
        last_updated_at_state_version: v.last_updated,
    })
}

pub(crate) fn encode(enc: &AddressBech32Encoder, node: &NodeId) -> Result<String, FungiblesError> {
    enc.encode(node.as_bytes())
        .map_err(|e| FungiblesError::Encode(format!("{e:?}")))
}

/// The cursor names the first item of the next page (inclusive, as the Gateway's does), in
/// base64: version (8 bytes) ‖ place (4) ‖ node id (30). Clients pass it back untouched.
pub(crate) fn encode_cursor(key: &OrderKey) -> String {
    let ((version, place), node) = key;
    cursor_text(
        &[
            &version.to_be_bytes()[..],
            &place.to_be_bytes(),
            node.as_bytes(),
        ]
        .concat(),
    )
}

fn decode_cursor(cursor: &str) -> Option<OrderKey> {
    let bytes = cursor_bytes(cursor)?;
    let (version, rest) = bytes.split_first_chunk::<8>()?;
    let (place, node) = rest.split_first_chunk::<4>()?;
    let node: [u8; NodeId::LENGTH] = node.try_into().ok()?;
    Some((
        (u64::from_be_bytes(*version), u32::from_be_bytes(*place)),
        NodeId(node),
    ))
}
