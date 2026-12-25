//! What the labs that read a node's database to interpret recorded answers share.

use std::io::BufRead as _;
use std::path::Path;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radixd_ingest::{
    BLUEPRINT_DEFINITIONS_PARTITION, SCHEMAS_PARTITION, blueprint_definition_key, blueprint_type,
    schema_entry, schema_key,
};
use radixd_state_seed::node_db::NodeDb;

/// The node's database at `db`, and how `network` writes and reads addresses.
pub(crate) fn open(
    db: &str,
    secondary: &str,
    network: &str,
) -> Result<(NodeDb, AddressBech32Encoder, AddressBech32Decoder), String> {
    let network =
        NetworkDefinition::from_str(network).map_err(|_| format!("unknown network {network}"))?;
    let view =
        NodeDb::open_secondary(Path::new(db), Path::new(secondary)).map_err(|e| e.to_string())?;
    Ok((
        view,
        AddressBech32Encoder::new(&network),
        AddressBech32Decoder::new(&network),
    ))
}

pub(crate) type Resolved = (VersionedScryptoSchema, LocalTypeId);

/// The schema and type a generic substitution names; `owner` stores the schema of a `Local` one.
pub(crate) fn resolve(
    view: &NodeDb,
    owner: &NodeId,
    sub: GenericSubstitution,
) -> Result<Resolved, String> {
    let bad = |e| format!("{e:?}");
    let (owner, ScopedTypeId(hash, type_id)) = match sub {
        GenericSubstitution::Local(scoped) => (*owner, scoped),
        GenericSubstitution::Remote(remote) => {
            let package = remote.package_address.into_node_id();
            let key = NodeDb::map_sort_key(&blueprint_definition_key(&remote.blueprint_name));
            let definition = view
                .substate(&package, BLUEPRINT_DEFINITIONS_PARTITION, &key)
                .map_err(bad)?
                .ok_or("no blueprint definition")?;
            let scoped = blueprint_type(&definition, &remote.type_name).ok_or("no such type")?;
            (package, scoped)
        }
    };
    let key = NodeDb::map_sort_key(&schema_key(&hash));
    let entry = view
        .substate(&owner, SCHEMAS_PARTITION, &key)
        .map_err(bad)?
        .ok_or("no schema")?;
    Ok((
        schema_entry(&entry).ok_or("schema does not decode")?,
        type_id,
    ))
}

/// The node id an address names.
pub(crate) fn node_named(decoder: &AddressBech32Decoder, address: &str) -> Result<NodeId, String> {
    let (_, bytes) = decoder
        .validate_and_decode(address)
        .map_err(|e| format!("{e:?}"))?;
    Ok(NodeId(bytes.try_into().map_err(|_| "not a node id")?))
}

/// The `response` of each recorded answer in a file of JSON lines.
pub(crate) fn responses(
    recording: &str,
) -> Result<impl Iterator<Item = Result<serde_json::Value, String>>, String> {
    let file = std::fs::File::open(recording).map_err(|e| e.to_string())?;
    Ok(std::io::BufReader::new(file).lines().map(|line| {
        let mut record: serde_json::Value =
            serde_json::from_str(&line.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        Ok(record["response"].take())
    }))
}
