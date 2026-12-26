//! Metadata values read by name and type: a value of another type than the one its key should
//! have counts as none.

use radix_common::data::scrypto::{scrypto_decode, scrypto_encode};
use radix_common::prelude::NodeId;
use radix_engine_interface::object_modules::metadata::MetadataValue;
use radixd_index_store::{Rows, Seeker, Table, View};

use crate::kv::entry_with;
use crate::nf_data::DataError;

/// The metadata of any entity as it stood at one version.
pub(super) struct NamedValues<'a> {
    seeker: Seeker<'a>,
    at: u64,
}

impl<'a> NamedValues<'a> {
    pub(super) fn new(store: &'a View<'a>, at: u64) -> Self {
        let seeker = store.seeker(Table::MetadataEntry);
        Self { seeker, at }
    }

    /// The value `node` has under `key`, if any.
    ///
    /// # Errors
    /// [`DataError`]: the store's, or a stored value that is not a metadata value.
    pub(super) fn value(
        &mut self,
        node: &NodeId,
        key: &str,
    ) -> Result<Option<MetadataValue>, DataError> {
        let key = scrypto_encode(key).map_err(|_| DataError::Malformed)?;
        let Some((_, Some(raw), _)) = entry_with(&mut self.seeker, node, &key, self.at)? else {
            return Ok(None);
        };
        scrypto_decode(&raw)
            .map(Some)
            .map_err(|_| DataError::Malformed)
    }

    /// The one address under `key`.
    ///
    /// # Errors
    /// Those of [`Self::value`].
    pub(super) fn address(
        &mut self,
        node: &NodeId,
        key: &str,
    ) -> Result<Option<NodeId>, DataError> {
        Ok(match self.value(node, key)? {
            Some(MetadataValue::GlobalAddress(address)) => Some(address.into_node_id()),
            _ => None,
        })
    }

    /// The list of addresses under `key`, empty when there is none.
    ///
    /// # Errors
    /// Those of [`Self::value`].
    pub(super) fn addresses(&mut self, node: &NodeId, key: &str) -> Result<Vec<NodeId>, DataError> {
        Ok(match self.value(node, key)? {
            Some(MetadataValue::GlobalAddressArray(list)) => list
                .into_iter()
                .map(|address| address.into_node_id())
                .collect(),
            _ => Vec::new(),
        })
    }
}
