//! `/state/entity/page/metadata`: an entity's metadata as it stood at a version, written as the
//! Gateway writes it (`EntityStateQuerier.EntityMetadata`, `MetadataPagedQuery`).
//!
//! The Gateway's rules, the same as for a key-value store's keys: the entity's key definitions
//! from the newest first sighting down (ties: the later one in its transaction first), at most
//! 50 000 of them read per page, those removed by then left out; `total_count` the entity's
//! entries holding a value then; a next cursor at the row after the page, or past the last
//! definition read when the read limit ends the page first. Each item: the key's name, the value
//! ([`crate::metadata_value`]), its lock and its last write.
//!
//! The entity is looked up as the Gateway's `GetEntity<Entity>` does: an entity created by then
//! (a global one by its creation version; an internal one when the index knows its parent); else
//! a pre-allocated account or identity address that never touched the ledger is answered with
//! the metadata it would have (`PreAllocatedEntityDataProvider`: `owner_keys` and a locked
//! `owner_badge`, last updated at 0, two in all); else the entity is not found.
//!
//! Known differences: the cursor is this index's own; an index seeded from a node's state dates
//! a key whose creating receipt it could not read by its entry's last write (see the seed's
//! report), and an internal entity counts as created since the index first saw it.

use radix_common::address::AddressBech32Encoder;
use radix_common::crypto::{Ed25519PublicKeyHash, PublicKeyHash, Secp256k1PublicKeyHash};
use radix_common::data::scrypto::scrypto_encode;
use radix_common::prelude::{EntityType, NodeId, NonFungibleLocalId};
use radix_engine_interface::object_modules::metadata::MetadataValue;
use radixd_index_store::{Store, Table};
use radixd_ingest::metadata_key_name;

use crate::kv::{DEFINITIONS_READ_LIMIT, KvError, count_in, definitions_page};
use crate::metadata_value::metadata_item_value;
use crate::model::EntityMetadataItem;
use crate::nf_data::DataError;

/// A page of metadata: (`total_count`, items, next cursor).
pub type MetadataPage = (u64, Vec<EntityMetadataItem>, Option<String>);

/// What the Gateway's entity lookup finds for an address at a version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    /// An entity the ledger holds then: its metadata is read from the index.
    Exists,
    /// A pre-allocated account or identity not on the ledger then: [`pre_allocated_page`].
    PreAllocated,
    /// Neither: the Gateway's `EntityNotFoundError`.
    NotFound,
}

fn is_pre_allocated(entity: &NodeId) -> bool {
    matches!(
        entity.entity_type(),
        Some(
            EntityType::GlobalPreallocatedSecp256k1Account
                | EntityType::GlobalPreallocatedEd25519Account
                | EntityType::GlobalPreallocatedSecp256k1Identity
                | EntityType::GlobalPreallocatedEd25519Identity
        )
    )
}

/// The Gateway's entity lookup at `at` (see the module's notes).
///
/// # Errors
/// The store's, or a malformed `global_entity` row.
pub fn lookup(store: &Store, entity: &NodeId, at: u64) -> Result<Lookup, DataError> {
    let exists = if entity.is_global() {
        match store.lookup(Table::GlobalEntity, entity.as_bytes())? {
            Some(row) => {
                let created = <[u8; 8]>::try_from(row.as_slice())
                    .map(u64::from_be_bytes)
                    .map_err(|_| DataError::Malformed)?;
                created <= at
            }
            None => false,
        }
    } else {
        store.lookup(Table::Parent, entity.as_bytes())?.is_some()
    };
    Ok(if exists {
        Lookup::Exists
    } else if is_pre_allocated(entity) {
        Lookup::PreAllocated
    } else {
        Lookup::NotFound
    })
}

/// A page of the entity's metadata at `at`: (`total_count`, items, next cursor).
///
/// # Errors
/// [`KvError::BadCursor`] for a cursor that is not one of this route's, or [`DataError`] (a
/// stored value that is not a metadata value among them).
pub fn metadata_page(
    store: &Store,
    enc: &AddressBech32Encoder,
    entity: &NodeId,
    at: u64,
    paging: (Option<&str>, usize),
) -> Result<MetadataPage, KvError> {
    metadata_page_reading(store, enc, entity, at, paging, DEFINITIONS_READ_LIMIT)
}

/// [`metadata_page`], reading at most `read_limit` key definitions.
fn metadata_page_reading(
    store: &Store,
    enc: &AddressBech32Encoder,
    entity: &NodeId,
    at: u64,
    paging: (Option<&str>, usize),
    read_limit: usize,
) -> Result<MetadataPage, KvError> {
    let tables = (Table::MetadataKeyOrder, Table::MetadataEntry);
    let (items, next) = definitions_page(
        store,
        tables,
        entity,
        at,
        paging,
        read_limit,
        |key, written, value, locked| {
            Ok(EntityMetadataItem {
                key: metadata_key_name(key).ok_or(DataError::Malformed)?,
                value: metadata_item_value(value, enc).ok_or(DataError::Malformed)?,
                is_locked: locked,
                last_updated_at_state_version: written,
            })
        },
    )?;
    let total = count_in(store, Table::MetadataCount, entity, at)?;
    Ok((total, items, next))
}

/// The metadata the Gateway gives a pre-allocated account or identity that never touched the
/// ledger: `owner_keys` (the hash its address is made from) and `owner_badge` (its address as a
/// bytes id, locked), both last updated at 0. `None` for another entity.
#[must_use]
pub fn pre_allocated_page(entity: &NodeId, enc: &AddressBech32Encoder) -> Option<MetadataPage> {
    let hash: [u8; 29] = entity.as_bytes().get(1..)?.try_into().ok()?;
    let key_hash = match entity.entity_type()? {
        EntityType::GlobalPreallocatedSecp256k1Account
        | EntityType::GlobalPreallocatedSecp256k1Identity => {
            PublicKeyHash::Secp256k1(Secp256k1PublicKeyHash(hash))
        }
        EntityType::GlobalPreallocatedEd25519Account
        | EntityType::GlobalPreallocatedEd25519Identity => {
            PublicKeyHash::Ed25519(Ed25519PublicKeyHash(hash))
        }
        _ => return None,
    };
    let badge = NonFungibleLocalId::bytes(entity.as_bytes().to_vec()).ok()?;
    let item = |key: &str, value: MetadataValue, is_locked| {
        Some(EntityMetadataItem {
            key: key.into(),
            value: metadata_item_value(&scrypto_encode(&value).ok()?, enc)?,
            is_locked,
            last_updated_at_state_version: 0,
        })
    };
    let items = vec![
        item(
            "owner_keys",
            MetadataValue::PublicKeyHashArray(vec![key_hash]),
            false,
        )?,
        item(
            "owner_badge",
            MetadataValue::NonFungibleLocalId(badge),
            true,
        )?,
    ];
    Some((2, items, None))
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod tests;
