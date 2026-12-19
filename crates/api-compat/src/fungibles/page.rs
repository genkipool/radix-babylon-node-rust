//! Building a page from an entity's vault rows: ordering, slicing and the cursors.

use super::*;

/// A resource's or a vault's place in the order, newest first: (first seen, node id).
pub(crate) type OrderKey = ((u64, u32), NodeId);

/// The entity's resources newest first by (first seen, resource), each with its vaults newest
/// first: a resource is first seen with its first vault.
pub(crate) fn by_resource(rows: Vec<VaultRow>) -> Vec<(OrderKey, Vec<VaultRow>)> {
    let mut grouped: BTreeMap<NodeId, Vec<VaultRow>> = BTreeMap::new();
    for row in rows {
        grouped.entry(row.resource).or_default().push(row);
    }
    let mut resources: Vec<(OrderKey, Vec<VaultRow>)> = grouped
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
    let resources = by_resource(rows);
    let total_count = resources.len() as u64;
    let from = start_of(&resources, request.cursor);
    let rest = resources.get(from..).unwrap_or_default();
    let next_cursor = rest.get(PAGE_SIZE).map(|(key, _)| encode_cursor(key));
    let items = rest
        .iter()
        .take(PAGE_SIZE)
        .map(|((_, resource), vaults)| item(enc, resource, vaults, request.per_vault))
        .collect::<Result<_, _>>()?;
    Ok(FungiblesPage {
        ledger_state,
        total_count,
        next_cursor,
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
) -> Result<FungibleVaultsPage, FungiblesError> {
    let (total_count, page, next_cursor) = resource_vaults(rows, resource, cursor)?;
    let items = page
        .iter()
        .map(|v| vault_item(enc, v))
        .collect::<Result<_, _>>()?;
    Ok(FungibleVaultsPage {
        ledger_state,
        total_count,
        next_cursor,
        items,
        address: encode(enc, owner)?,
        resource_address: encode(enc, resource)?,
    })
}

/// One resource's vaults among `rows`, newest first: their count, the page from `cursor` and
/// the next page's cursor.
pub(crate) fn resource_vaults(
    rows: Vec<VaultRow>,
    resource: &NodeId,
    cursor: Option<&str>,
) -> Result<(u64, Vec<VaultRow>, Option<String>), FungiblesError> {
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
    Ok((total_count, page, next_cursor))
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

/// A cursor of this index's: its bytes in base64, a text the Gateway's `Base64` rule takes.
pub(crate) fn cursor_text(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The bytes of a cursor [`cursor_text`] wrote (`None` for any other text).
pub(crate) fn cursor_bytes(cursor: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(cursor)
        .ok()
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
