//! What the labs that read an index share.

use std::str::FromStr as _;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::network::NetworkDefinition;
use radixd_index_store::Store;

/// The index at `index`, and how `network` writes and reads addresses.
pub(crate) fn open(
    index: &str,
    network: &str,
) -> Result<(Store, AddressBech32Encoder, AddressBech32Decoder), String> {
    let network =
        NetworkDefinition::from_str(network).map_err(|_| format!("unknown network {network}"))?;
    let store = Store::open(std::path::Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    Ok((
        store,
        AddressBech32Encoder::new(&network),
        AddressBech32Decoder::new(&network),
    ))
}
