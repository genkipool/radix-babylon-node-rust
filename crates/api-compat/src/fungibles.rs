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

use std::collections::BTreeMap;

use radix_common::address::AddressBech32Encoder;
use radix_common::math::{CheckedAdd, Decimal, I192};
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{
    Rows, StoreError, Table, View, decode_entity_vault, decode_entity_vault_key,
    decode_vault_balance, versioned_key,
};

use crate::model::{
    FungibleItem, FungiblesPage, LedgerState, ResourceVaultsPage, VaultItem, VaultsPage,
};

/// Resources per page, and vaults per resource: the Gateway's default page size, which this
/// route uses whatever the request asks.
pub const PAGE_SIZE: usize = 100;

mod page;

pub(crate) use page::{encode, encode_cursor, resource_vaults_page, resources_page};
pub use page::{page_from_rows, vaults_page_from_rows};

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
    store: &View<'_>,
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
pub fn entity_rows(store: &View<'_>, owner: &NodeId) -> Result<Vec<VaultRow>, FungiblesError> {
    vault_rows(store, owner, EntityType::InternalFungibleVault)
}

/// A vault as its owner's row names it: its resource, the vault, and when it was created
/// (version, place in that transaction).
type OwnedVault = (NodeId, NodeId, (u64, u32));

/// The vaults of one kind the entity ever owned, whether or not they still exist.
fn owned_vaults(
    store: &View<'_>,
    owner: &NodeId,
    kind: EntityType,
) -> Result<Vec<OwnedVault>, FungiblesError> {
    let mut out = Vec::new();
    for (key, value) in store.scan_prefix(Table::EntityVault, owner.as_bytes())? {
        let bad = || FungiblesError::BadRow(hex::encode(&key));
        let (_, resource, vault) = decode_entity_vault_key(&key).ok_or_else(bad)?;
        let vault = NodeId(vault);
        if vault.entity_type() == Some(kind) {
            let created = decode_entity_vault(&value).ok_or_else(bad)?;
            out.push((NodeId(resource), vault, created));
        }
    }
    Ok(out)
}

/// The entity's vaults of one kind (fungible or non-fungible) that still exist; a
/// non-fungible vault's amount is its count of ids.
///
/// # Errors
/// [`FungiblesError::Store`] or [`FungiblesError::BadRow`].
pub fn vault_rows(
    store: &View<'_>,
    owner: &NodeId,
    kind: EntityType,
) -> Result<Vec<VaultRow>, FungiblesError> {
    let mut rows = Vec::new();
    for (resource, vault, created) in owned_vaults(store, owner, kind)? {
        let bad = || FungiblesError::BadRow(hex::encode(vault.as_bytes()));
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
    store: &View<'_>,
    owner: &NodeId,
    kind: EntityType,
    version: u64,
) -> Result<Option<Vec<VaultRow>>, FungiblesError> {
    let mut rows = Vec::new();
    let mut history = store.seeker(Table::VaultHistory);
    for (resource, vault, created) in owned_vaults(store, owner, kind)? {
        let bad = || FungiblesError::BadRow(hex::encode(vault.as_bytes()));
        if created.0 > version {
            continue;
        }
        let Some((last_updated, balance)) = history.last_versioned(vault.as_bytes(), version)?
        else {
            return Ok(None);
        };
        // Deleted by then.
        if balance.is_empty() {
            continue;
        }
        let attos: [u8; 24] = balance.as_slice().try_into().map_err(|_| bad())?;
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

/// Whether the entity's fungibles answer at `version` is the one it has now: none of its vaults
/// was created or written after `version`, and no transaction after it changed its balances
/// (which also catches a vault deleted since). `rows` are the entity's current vaults.
///
/// # Errors
/// [`FungiblesError::Store`].
pub fn unchanged_since(
    store: &View<'_>,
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
    no_transaction_since(store, owner, version)
}

/// Whether no transaction after `version` changed the entity's balances or its vaults' ids.
///
/// # Errors
/// [`FungiblesError::Store`].
pub(crate) fn no_transaction_since(
    store: &View<'_>,
    owner: &NodeId,
    version: u64,
) -> Result<bool, FungiblesError> {
    let after = versioned_key(owner.as_bytes(), version.saturating_add(1));
    Ok(match store.first_at_or_after(Table::EntityTx, &after)? {
        Some((key, _)) => !key.starts_with(owner.as_bytes()),
        None => true,
    })
}

#[cfg(test)]
#[path = "fungibles/tests/mod.rs"]
mod tests;
