//! `/state/non-fungible/data`: each asked id's data as it stood at a version, written as the
//! Gateway writes it (`NonFungibleIdData`): the payload's hex and its programmatic JSON, read
//! with the resource's data schema; burned ids without data.

use std::collections::HashSet;

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::model::NonFungibleIdType;
use radix_common::data::scrypto::scrypto_decode;
use radix_common::prelude::{
    GenericSubstitution, LocalTypeId, NodeId, SchemaHash, ScopedTypeId, VersionedScryptoSchema,
};
use radixd_index_store::{
    PLACE_UNKNOWN, Rows, StoreError, Table, View, blueprint_type_key, decode_blueprint_type,
    decode_first_seen, decode_nf_data, node_entry_key, schema_row_key,
};

use radixd_indexer::RowError;
use radixd_ingest::storage_order_place;

use crate::location::id_key;
use crate::model::{NonFungibleDataItem, ScryptoSborValue};
use crate::sbor_json::programmatic_json;

/// Why data does not read.
#[derive(Debug)]
pub enum DataError {
    /// The index did not read.
    Store(StoreError),
    /// A malformed row, or a schema or type the index does not hold.
    Malformed,
    /// The index cannot tell an asked id's state at that version: its mint or its data are only
    /// known from a later version (the seed reads the node's state as it stands).
    Unknowable,
}

impl From<StoreError> for DataError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

impl From<RowError> for DataError {
    fn from(e: RowError) -> Self {
        match e {
            RowError::Store(e) => Self::Store(e),
            RowError::Malformed => Self::Malformed,
        }
    }
}

/// The Gateway's name for an id type.
#[must_use]
pub(crate) fn id_type_name(kind: NonFungibleIdType) -> &'static str {
    match kind {
        NonFungibleIdType::String => "String",
        NonFungibleIdType::Integer => "Integer",
        NonFungibleIdType::Bytes => "Bytes",
        NonFungibleIdType::RUID => "Ruid",
    }
}

/// A resource's id type.
///
/// # Errors
/// [`DataError`].
pub(crate) fn id_type(store: &View<'_>, resource: &NodeId) -> Result<NonFungibleIdType, DataError> {
    let row = store
        .lookup(Table::NfIdType, resource.as_bytes())?
        .ok_or(DataError::Malformed)?;
    scrypto_decode(&row).map_err(|_| DataError::Malformed)
}

/// A resource's data schema and the type its data has in it: the type is the resource's own
/// (`Local`) or named by a package blueprint (`Remote`); the schema is stored by the resource or
/// that package.
///
/// # Errors
/// [`DataError`].
pub(crate) fn data_schema(
    store: &View<'_>,
    resource: &NodeId,
) -> Result<(VersionedScryptoSchema, LocalTypeId), DataError> {
    let row = store
        .lookup(Table::NfDataType, resource.as_bytes())?
        .ok_or(DataError::Malformed)?;
    let substitution = scrypto_decode(&row).map_err(|_| DataError::Malformed)?;
    substitution_schema(store, resource, &substitution)
}

/// The schema and type a generic substitution names: `owner`'s own (`Local`) or a package
/// blueprint's (`Remote`).
///
/// # Errors
/// [`DataError`].
pub(crate) fn substitution_schema(
    store: &View<'_>,
    owner: &NodeId,
    substitution: &GenericSubstitution,
) -> Result<(VersionedScryptoSchema, LocalTypeId), DataError> {
    let (owner, ScopedTypeId(hash, type_id)) = match substitution.clone() {
        GenericSubstitution::Local(scoped) => (*owner, scoped),
        GenericSubstitution::Remote(remote) => {
            let package = remote.package_address.into_node_id();
            let key = blueprint_type_key(
                package.as_bytes(),
                &remote.blueprint_name,
                &remote.type_name,
            );
            let row = store
                .lookup(Table::BlueprintType, &key)?
                .ok_or(DataError::Malformed)?;
            let (hash, type_id) = decode_blueprint_type(&row).ok_or(DataError::Malformed)?;
            let hash = SchemaHash(radix_common::crypto::Hash(hash));
            let type_id = scrypto_decode(type_id).map_err(|_| DataError::Malformed)?;
            (package, ScopedTypeId(hash, type_id))
        }
    };
    let schema = store
        .lookup(Table::Schema, &schema_row_key(owner.as_bytes(), &hash.0.0))?
        .ok_or(DataError::Malformed)?;
    Ok((
        scrypto_decode(&schema).map_err(|_| DataError::Malformed)?,
        type_id,
    ))
}

/// The asked ids minted at or before `at`, each with its data as it stood then, ordered as the
/// Gateway orders them: latest mint first (ties: the later place in its transaction first, or,
/// places unknown, the greater hash first: see `storage_order_place`).
/// Ids asked twice are answered once; ids not in their canonical form, or never minted by then,
/// are left out.
///
/// # Errors
/// [`DataError`]; [`DataError::Unknowable`] when an asked id's state at `at` is not known.
pub(crate) fn read_data(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    resource: &NodeId,
    ids: &[String],
    at: u64,
) -> Result<Vec<NonFungibleDataItem>, DataError> {
    let mut schema = None;
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for text in ids {
        let Some(key) = id_key(text) else { continue };
        if !seen.insert(key.clone()) {
            continue;
        }
        let Some(row) = store.lookup(Table::NfMint, &node_entry_key(resource.as_bytes(), &key))?
        else {
            continue;
        };
        let (minted, place) = decode_first_seen(&row).ok_or(DataError::Malformed)?;
        if minted > at {
            // An unverified mint version is its id's first known write, maybe after the mint.
            if place == PLACE_UNKNOWN {
                return Err(DataError::Unknowable);
            }
            continue;
        }
        let (written, payload) = data_at(store, resource, &key, at)?;
        let data = match payload {
            None => None,
            Some(payload) => {
                if schema.is_none() {
                    schema = Some(data_schema(store, resource)?);
                }
                let (schema, type_id) = schema.as_ref().ok_or(DataError::Malformed)?;
                let json = programmatic_json(&payload, schema, *type_id, enc)
                    .ok_or(DataError::Malformed)?;
                Some(ScryptoSborValue {
                    raw_hex: hex::encode(&payload),
                    programmatic_json: json,
                })
            }
        };
        found.push((
            (minted, storage_order_place(place, PLACE_UNKNOWN, &key)),
            NonFungibleDataItem {
                non_fungible_id: text.clone(),
                is_burned: data.is_none(),
                data,
                last_updated_at_state_version: written,
            },
        ));
    }
    found.sort_by_key(|(order, _)| std::cmp::Reverse(*order));
    Ok(found.into_iter().map(|(_, item)| item).collect())
}

/// An id's last data write at or before `at`: its version and payload (`None` when emptied).
fn data_at(
    store: &View<'_>,
    resource: &NodeId,
    id: &[u8],
    at: u64,
) -> Result<(u64, Option<Vec<u8>>), DataError> {
    let prefix = node_entry_key(resource.as_bytes(), id);
    let Some((version, value)) = store.last_versioned(Table::NfData, &prefix, at)? else {
        return Err(DataError::Unknowable);
    };
    let payload = decode_nf_data(&value).ok_or(DataError::Malformed)?;
    Ok((version, payload.map(<[u8]>::to_vec)))
}

#[cfg(test)]
#[path = "nf_data_tests.rs"]
pub(crate) mod tests;
