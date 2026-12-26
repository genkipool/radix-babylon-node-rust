//! Addresses as the API writes them.

use radix_common::address::AddressBech32Encoder;
use radix_common::prelude::NodeId;

use crate::nf_data::DataError;

/// The address of `node` in the network of `enc`.
pub(crate) fn encode(enc: &AddressBech32Encoder, node: &NodeId) -> Result<String, DataError> {
    enc.encode(node.as_bytes())
        .map_err(|_| DataError::Malformed)
}
