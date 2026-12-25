//! `/state/non-fungible/location`: the vault each asked id is in, with that vault's parent and
//! global ancestors, or that it was burned (the Gateway's `NonFungibleIdLocation`).

use std::collections::HashMap;
use std::str::FromStr;

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::model::NonFungibleLocalId;
use radix_common::data::scrypto::scrypto_encode;
use radix_common::types::NodeId;
use radixd_index_store::{Rows, StoreError, Table, View, decode_nf_location, node_entry_key};

use crate::details;
use crate::model::NonFungibleLocationItem;
use crate::nf_data::DataError;

/// Why a location does not read.
#[derive(Debug)]
pub(crate) enum LocationError {
    /// The store failed to read (the routes answer 500 without its detail).
    Store,
    /// A malformed `nf_location` row, or a vault without a parent row.
    Malformed,
}

impl From<StoreError> for LocationError {
    fn from(_: StoreError) -> Self {
        Self::Store
    }
}

/// The id's SBOR key when `text` is an id in its canonical form (the Gateway matches the text
/// against the ids it stored, so another spelling of the same id finds nothing).
pub(crate) fn id_key(text: &str) -> Option<Vec<u8>> {
    let id = NonFungibleLocalId::from_str(text).ok()?;
    (id.to_string() == text)
        .then(|| scrypto_encode(&id).ok())
        .flatten()
}

/// A vault's parent and global ancestor.
fn ancestors(store: &View<'_>, vault: &NodeId) -> Result<(NodeId, NodeId), LocationError> {
    match details::ancestors(store, vault) {
        Ok(Some((parent, _, root))) => Ok((parent, root)),
        Err(DataError::Store(_)) => Err(LocationError::Store),
        Ok(None) | Err(DataError::Malformed | DataError::Unknowable) => {
            Err(LocationError::Malformed)
        }
    }
}

/// The global entity holding `vault`, if the index knows its parent.
///
/// # Errors
/// [`LocationError`].
pub(crate) fn holder(store: &View<'_>, vault: &NodeId) -> Result<Option<NodeId>, LocationError> {
    if store.lookup(Table::Parent, vault.as_bytes())?.is_none() {
        return Ok(None);
    }
    Ok(Some(ancestors(store, vault)?.1))
}

/// The asked ids the index knows, in the order asked, each with the version its location was
/// last written at (an earlier read is the same while that is at or before it).
///
/// # Errors
/// [`LocationError`].
pub(crate) fn locate(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    resource: &NodeId,
    ids: &[String],
) -> Result<Vec<NonFungibleLocationItem>, LocationError> {
    let mut seen: HashMap<NodeId, (String, String)> = HashMap::new();
    let mut out = Vec::new();
    for text in ids {
        let Some(key) = id_key(text) else { continue };
        let Some(row) = store.lookup(
            Table::NfLocation,
            &node_entry_key(resource.as_bytes(), &key),
        )?
        else {
            continue;
        };
        let (version, vault) = decode_nf_location(&row).ok_or(LocationError::Malformed)?;
        let item = match vault {
            None => NonFungibleLocationItem {
                non_fungible_id: text.clone(),
                owning_vault_address: None,
                owning_vault_parent_ancestor_address: None,
                owning_vault_global_ancestor_address: None,
                is_burned: true,
                last_updated_at_state_version: version,
            },
            Some(vault) => {
                let vault = NodeId(vault);
                let (parent, global) = match seen.get(&vault) {
                    Some(known) => known.clone(),
                    None => {
                        let (p, g) = ancestors(store, &vault)?;
                        let named = (address(enc, &p)?, address(enc, &g)?);
                        seen.insert(vault, named.clone());
                        named
                    }
                };
                NonFungibleLocationItem {
                    non_fungible_id: text.clone(),
                    owning_vault_address: Some(address(enc, &vault)?),
                    owning_vault_parent_ancestor_address: Some(parent),
                    owning_vault_global_ancestor_address: Some(global),
                    is_burned: false,
                    last_updated_at_state_version: version,
                }
            }
        };
        out.push(item);
    }
    Ok(out)
}

fn address(enc: &AddressBech32Encoder, node: &NodeId) -> Result<String, LocationError> {
    enc.encode(node.as_bytes())
        .map_err(|_| LocationError::Malformed)
}
