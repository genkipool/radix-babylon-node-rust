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
    MINT_PLACE_UNKNOWN, Store, StoreError, Table, blueprint_type_key, decode_nf_data,
    decode_nf_mint, nf_data_key,
};

use radixd_ingest::storage_order_place;

use crate::location::id_key;
use crate::model::{NonFungibleDataItem, ScryptoSborValue};
use crate::sbor_json::programmatic_json;

/// Why data does not read.
#[derive(Debug)]
pub enum DataError {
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
pub(crate) fn id_type(store: &Store, resource: &NodeId) -> Result<NonFungibleIdType, DataError> {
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
    store: &Store,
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
    store: &Store,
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
            let (hash, type_id) = row.split_at_checked(32).ok_or(DataError::Malformed)?;
            let hash = SchemaHash(radix_common::crypto::Hash(
                hash.try_into().map_err(|_| DataError::Malformed)?,
            ));
            let type_id = scrypto_decode(type_id).map_err(|_| DataError::Malformed)?;
            (package, ScopedTypeId(hash, type_id))
        }
    };
    let schema = store
        .lookup(Table::Schema, &[owner.as_bytes(), &hash.0.0[..]].concat())?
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
    store: &Store,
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
        let Some(row) = store.lookup(Table::NfMint, &[resource.as_bytes(), &key[..]].concat())?
        else {
            continue;
        };
        let (minted, place) = decode_nf_mint(&row).ok_or(DataError::Malformed)?;
        if minted > at {
            // An unverified mint version is its id's first known write, maybe after the mint.
            if place == MINT_PLACE_UNKNOWN {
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
            (minted, storage_order_place(place, MINT_PLACE_UNKNOWN, &key)),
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
    store: &Store,
    resource: &NodeId,
    id: &[u8],
    at: u64,
) -> Result<(u64, Option<Vec<u8>>), DataError> {
    let prefix = [resource.as_bytes(), id].concat();
    let Some((key, value)) =
        store.last_at_or_before(Table::NfData, &nf_data_key(resource.as_bytes(), id, at))?
    else {
        return Err(DataError::Unknowable);
    };
    let version = key
        .strip_prefix(&prefix[..])
        .and_then(|v| <[u8; 8]>::try_from(v).ok())
        .map(u64::from_be_bytes)
        .ok_or(DataError::Unknowable)?;
    let payload = decode_nf_data(&value).ok_or(DataError::Malformed)?;
    Ok((version, payload.map(<[u8]>::to_vec)))
}

#[cfg(test)]
#[path = "nf_data_tests.rs"]
mod tests;
