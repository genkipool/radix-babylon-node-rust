//! Checks the programmatic JSON of recorded `state/key-value-store/{keys,data}` answers: each
//! store's key and value types are resolved from a node's database (its `TypeInfo`, then the
//! store's own schema partition or a package blueprint's), each recorded `raw_hex` converted,
//! and the result compared with the Gateway's `programmatic_json`.
//! `kv_lab <node db> <secondary dir> <stokenet|mainnet> <recordings.jsonl>...`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::io::BufRead;
use std::path::Path;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radixd_api_compat::sbor_json::programmatic_json;
use radixd_ingest::{
    BLUEPRINT_DEFINITIONS_PARTITION, SCHEMAS_PARTITION, blueprint_definition_key, blueprint_type,
    kv_types, schema_entry, schema_key,
};
use radixd_state_seed::node_db::NodeDb;

type Resolved = (VersionedScryptoSchema, LocalTypeId);

/// The schema and type a generic substitution names; `owner` stores the schema of a `Local` one.
fn resolve(view: &NodeDb, owner: &NodeId, sub: GenericSubstitution) -> Result<Resolved, String> {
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

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, db, sec, network, recordings @ ..] = args.as_slice() else {
        return Err(
            "usage: kv_lab <node db> <secondary dir> <network> <recordings.jsonl>...".into(),
        );
    };
    let network = match network.as_str() {
        "stokenet" => NetworkDefinition::stokenet(),
        "mainnet" => NetworkDefinition::mainnet(),
        _ => return Err("network: stokenet or mainnet".into()),
    };
    let (encoder, decoder) = (
        AddressBech32Encoder::new(&network),
        AddressBech32Decoder::new(&network),
    );
    let view = NodeDb::open_secondary(Path::new(db), Path::new(sec)).map_err(|e| e.to_string())?;
    let (mut same, mut different, mut unresolved) = (0u32, 0u32, 0u32);
    for recording in recordings {
        let file = std::fs::File::open(recording).map_err(|e| e.to_string())?;
        for line in std::io::BufReader::new(file).lines() {
            let record: serde_json::Value = serde_json::from_str(&line.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            let answer = &record["response"];
            let Some(address) = answer["key_value_store_address"].as_str() else {
                continue;
            };
            let (_, bytes) = decoder
                .validate_and_decode(address)
                .map_err(|e| format!("{e:?}"))?;
            let store = NodeId(bytes.try_into().map_err(|_| "not a node id")?);
            let types = view
                .substate(&store, 0, &[0])
                .map_err(|e| format!("{e:?}"))?
                .and_then(|info| kv_types(&info))
                .ok_or("no key-value store type info")
                .and_then(|(k, v)| {
                    Ok((
                        resolve(&view, &store, k).map_err(|_| "key type")?,
                        resolve(&view, &store, v).map_err(|_| "value type")?,
                    ))
                });
            let ((key_schema, key_type), (value_schema, value_type)) = match types {
                Ok(found) => found,
                Err(why) => {
                    println!("{address}: unresolved, {why}");
                    unresolved += 1;
                    continue;
                }
            };
            let items = answer["entries"]
                .as_array()
                .or(answer["items"].as_array())
                .into_iter()
                .flatten();
            for item in items {
                for (part, schema, type_id) in [
                    ("key", &key_schema, key_type),
                    ("value", &value_schema, value_type),
                ] {
                    let Some(raw) = item[part]["raw_hex"].as_str() else {
                        continue;
                    };
                    let payload = hex::decode(raw).map_err(|e| e.to_string())?;
                    let ours = programmatic_json(&payload, schema, type_id, &encoder);
                    if ours.as_ref() == Some(&item[part]["programmatic_json"]) {
                        same += 1;
                    } else {
                        different += 1;
                        println!(
                            "{address} {part}: ours {} | gateway {}",
                            ours.map(|v| v.to_string()).unwrap_or_default(),
                            item[part]["programmatic_json"]
                        );
                    }
                }
            }
        }
    }
    println!("same {same} different {different} unresolved stores {unresolved}");
    Ok(())
}
