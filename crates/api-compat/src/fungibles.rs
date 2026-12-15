//! `POST /state/entity/page/fungibles`: an entity's fungible resources, globally or per vault.
//!
//! The Gateway's rules, from `EntityStateQuerier.EntityFungibleResourcesPage` and
//! `EntityFungibleResourcesAndVaultsPagedQuery` (checked against the live Gateway):
//! - resources come newest first by (first seen, row id); vaults within a resource the same;
//!   row ids follow the creating receipt's order, which the index keeps as the vault's place
//!   among the vaults its transaction created ([`radixd_index_store::decode_entity_vault`]);
//! - a resource is first seen with its first vault;
//! - pages hold 100 resources and 100 vaults per resource whatever `limit_per_page` asks
//!   (the route passes the default page size, not the request's);
//! - vaults with a zero balance are listed.
//!
//! Known differences, kept small and written down:
//! - a vault deleted and a new one created for the same resource: the Gateway keeps the
//!   resource's first-seen version from the deleted one; here it comes from the vaults that
//!   exist;
//! - a vault whose creating receipt is pruned has no known place; ties among those fall back
//!   to the node id, newest-looking first;
//! - `Global` amounts are the sum over the entity's vaults and the last update the newest
//!   vault update. For an account (one vault per resource) both are exact; for a component
//!   with several vaults of a resource, a transaction that moves value between them without
//!   changing the sum counts as an update here and not in the Gateway.
//! - the cursor reads the current state: a page asked for after the index moved on is read
//!   at the new state (the Gateway pins the version of the first page).

use std::collections::BTreeMap;

use radix_common::address::AddressBech32Encoder;
use radix_common::math::{CheckedAdd, Decimal, I192};
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{
    Store, StoreError, Table, decode_entity_vault, decode_vault_balance, vault_history_key,
};

use crate::model::{
    FungibleItem, FungibleVaultsPage, FungiblesPage, LedgerState, VaultItem, VaultsPage,
};

/// Resources per page, and vaults per resource: the Gateway's default page size, which this
/// route uses whatever the request asks.
pub const PAGE_SIZE: usize = 100;

/// What the request asks for, already parsed and checked by the HTTP layer.
#[derive(Debug, Clone)]
pub struct FungiblesRequest<'a> {
    /// The entity, decoded from `address`.
    pub owner: NodeId,
    /// `address` as the request gave it (the answer echoes it).
    pub address: &'a str,
    /// `aggregation_level: Vault`.
    pub per_vault: bool,
    /// `cursor`, as a previous answer gave it.
    pub cursor: Option<&'a str>,
}

/// Why an answer could not be built.
#[derive(Debug, PartialEq, Eq)]
pub enum FungiblesError {
    Store(StoreError),
    /// A row that is not what the index writes (a bug or a damaged index).
    BadRow(String),
    /// An address that does not encode (a node id of no known entity type).
    Encode(String),
    /// More attos than a `Decimal` holds, summing an entity's vaults.
    Overflow,
}

impl From<StoreError> for FungiblesError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

/// One of the entity's vaults as the index holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultRow {
    pub resource: NodeId,
    pub vault: NodeId,
    /// (creation version, place in that transaction).
    pub created: (u64, u32),
    pub amount: Decimal,
    pub last_updated: u64,
}

/// The answer, read from the index.
///
/// # Errors
/// [`FungiblesError`].
pub fn fungibles_page(
    store: &Store,
    enc: &AddressBech32Encoder,
    ledger_state: LedgerState,
    request: &FungiblesRequest<'_>,
) -> Result<FungiblesPage, FungiblesError> {
    let rows = entity_rows(store, &request.owner)?;
    page_from_rows(rows, enc, ledger_state, request)
}

/// The entity's vaults, from `entity_vault` and `vault_balance`.
///
/// # Errors
/// [`FungiblesError::Store`] or [`FungiblesError::BadRow`].
pub fn entity_rows(store: &Store, owner: &NodeId) -> Result<Vec<VaultRow>, FungiblesError> {
    vault_rows(store, owner, EntityType::InternalFungibleVault)
}

/// The entity's vaults of one kind (fungible or non-fungible) that still exist; a
/// non-fungible vault's amount is its count of ids.
///
/// # Errors
/// [`FungiblesError::Store`] or [`FungiblesError::BadRow`].
pub fn vault_rows(
    store: &Store,
    owner: &NodeId,
    kind: EntityType,
) -> Result<Vec<VaultRow>, FungiblesError> {
    let mut rows = Vec::new();
    for (key, value) in store.scan_prefix(Table::EntityVault, owner.as_bytes())? {
        let bad = || FungiblesError::BadRow(hex::encode(&key));
        let resource = node_at(&key, 1).ok_or_else(bad)?;
        let vault = node_at(&key, 2).ok_or_else(bad)?;
        if vault.entity_type() != Some(kind) {
            continue;
        }
        let created = decode_entity_vault(&value).ok_or_else(bad)?;
        // A vault the index has no balance for was deleted after its row was written.
        let Some(balance) = store.lookup(Table::VaultBalance, vault.as_bytes())? else {
            continue;
        };
        let (attos, last_updated) = decode_vault_balance(&balance).ok_or_else(bad)?;
        rows.push(VaultRow {
            resource,
            vault,
            created,
            amount: Decimal::from_attos(I192::from_le_bytes(&attos)),
            last_updated,
        });
    }
    Ok(rows)
}

/// The entity's vaults of one kind as they stood at `version`, from their balance history:
/// vaults created after it left out, each with its last balance written at or before it.
/// `None` when a vault that existed then has no history that far back (a seed starts each
/// vault's history at its last write).
///
/// # Errors
/// [`FungiblesError::Store`] or [`FungiblesError::BadRow`].
pub fn vault_rows_at(
    store: &Store,
    owner: &NodeId,
    kind: EntityType,
    version: u64,
) -> Result<Option<Vec<VaultRow>>, FungiblesError> {
    let mut rows = Vec::new();
    for (key, value) in store.scan_prefix(Table::EntityVault, owner.as_bytes())? {
        let bad = || FungiblesError::BadRow(hex::encode(&key));
        let resource = node_at(&key, 1).ok_or_else(bad)?;
        let vault = node_at(&key, 2).ok_or_else(bad)?;
        if vault.entity_type() != Some(kind) {
            continue;
        }
        let created = decode_entity_vault(&value).ok_or_else(bad)?;
        if created.0 > version {
            continue;
        }
        let at = vault_history_key(vault.as_bytes(), version);
        let Some((written, balance)) = store
            .last_at_or_before(Table::VaultHistory, &at)?
            .filter(|(k, _)| k.starts_with(vault.as_bytes()))
        else {
            return Ok(None);
        };
        // Deleted by then.
        if balance.is_empty() {
            continue;
        }
        let attos: [u8; 24] = balance.as_slice().try_into().map_err(|_| bad())?;
        let last_updated = written
            .get(NodeId::LENGTH..)
            .and_then(|v| v.try_into().ok())
            .map(u64::from_be_bytes)
            .ok_or_else(bad)?;
        rows.push(VaultRow {
            resource,
            vault,
            created,
            amount: Decimal::from_attos(I192::from_le_bytes(&attos)),
            last_updated,
        });
    }
    Ok(Some(rows))
}

fn node_at(key: &[u8], index: usize) -> Option<NodeId> {
    let start = index * NodeId::LENGTH;
    key.get(start..start + NodeId::LENGTH)?
        .try_into()
        .ok()
        .map(NodeId)
}

/// Whether the entity's fungibles answer at `version` is the one it has now: none of its vaults
/// was created or written after `version`, and no transaction after it changed its balances
/// (which also catches a vault deleted since). `rows` are the entity's current vaults.
///
/// # Errors
/// [`FungiblesError::Store`].
pub fn unchanged_since(
    store: &Store,
    owner: &NodeId,
    rows: &[VaultRow],
    version: u64,
) -> Result<bool, FungiblesError> {
    if rows
        .iter()
        .any(|r| r.created.0 > version || r.last_updated > version)
    {
        return Ok(false);
    }
    let after = [owner.as_bytes(), &version.saturating_add(1).to_be_bytes()].concat();
    Ok(match store.first_at_or_after(Table::EntityTx, &after)? {
        Some((key, _)) => !key.starts_with(owner.as_bytes()),
        None => true,
    })
}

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
/// hex: version (8 bytes) ‖ place (4) ‖ node id (30). Clients pass it back untouched.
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

#[cfg(test)]
#[path = "fungibles/tests/mod.rs"]
mod tests;
