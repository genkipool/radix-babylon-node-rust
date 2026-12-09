//! Checks the programmatic JSON of recorded `state/non-fungible/data` answers: each resource's
//! data schema is resolved from a node's database (its `TypeInfo`, then its own schema
//! partition or a package blueprint's), each recorded `raw_hex` converted, and the result
//! compared with the Gateway's `programmatic_json`.
//! `nf_data_lab <node db> <secondary dir> <recordings.jsonl> <stokenet|mainnet>`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::io::BufRead;
use std::path::Path;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::network::NetworkDefinition;
use radix_common::prelude::*;
use radixd_api_compat::sbor_json::programmatic_json;
use radixd_ingest::{
    BLUEPRINT_DEFINITIONS_PARTITION, SCHEMAS_PARTITION, blueprint_definition_key, blueprint_type,
    data_type, id_type, schema_entry, schema_key,
};
use radixd_state_seed::node_db::NodeDb;

/// The resource's data schema and type, or why not.
fn resolve(
    view: &NodeDb,
    resource: &NodeId,
) -> Result<(VersionedScryptoSchema, LocalTypeId), String> {
    let bad = |e| format!("{e:?}");
    let type_info = view
        .substate(resource, 0, &[0])
        .map_err(bad)?
        .ok_or("no TypeInfo")?;
    let (owner, ScopedTypeId(hash, type_id)) = match data_type(&type_info).ok_or("no data type")? {
        GenericSubstitution::Local(scoped) => (*resource, scoped),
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
    let [_, db, sec, recordings, network] = args.as_slice() else {
        return Err(
            "usage: nf_data_lab <node db> <secondary dir> <recordings.jsonl> <network>".into(),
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
    let file = std::fs::File::open(recordings).map_err(|e| e.to_string())?;
    let (mut same, mut different, mut unresolved) = (0u32, 0u32, 0u32);
    let (mut same_kind, mut different_kind) = (0u32, 0u32);
    for line in std::io::BufReader::new(file).lines() {
        let record: serde_json::Value =
            serde_json::from_str(&line.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let answer = &record["response"];
        let Some(address) = answer["resource_address"].as_str() else {
            continue;
        };
        let (_, bytes) = decoder
            .validate_and_decode(address)
            .map_err(|e| format!("{e:?}"))?;
        let resource = NodeId(bytes.try_into().map_err(|_| "not a node id")?);
        let kind = view
            .substate(&resource, 64, &[0])
            .ok()
            .flatten()
            .and_then(|field| id_type(&field))
            .map(|t| match t {
                NonFungibleIdType::String => "String",
                NonFungibleIdType::Integer => "Integer",
                NonFungibleIdType::Bytes => "Bytes",
                NonFungibleIdType::RUID => "Ruid",
            });
        if kind == answer["non_fungible_id_type"].as_str() {
            same_kind += 1;
        } else {
            println!(
                "{address}: id type ours {kind:?} gateway {}",
                answer["non_fungible_id_type"]
            );
            different_kind += 1;
        }
        let (schema, type_id) = match resolve(&view, &resource) {
            Ok(found) => found,
            Err(why) => {
                println!("{address}: unresolved, {why}");
                unresolved += 1;
                continue;
            }
        };
        for item in answer["non_fungible_ids"].as_array().into_iter().flatten() {
            let Some(raw) = item["data"]["raw_hex"].as_str() else {
                continue;
            };
            let payload = hex::decode(raw).map_err(|e| e.to_string())?;
            let ours = programmatic_json(&payload, &schema, type_id, &encoder);
            if ours.as_ref() == Some(&item["data"]["programmatic_json"]) {
                same += 1;
            } else {
                different += 1;
                println!(
                    "{address} {}: ours {} | gateway {}",
                    item["non_fungible_id"],
                    ours.map(|v| v.to_string())
                        .unwrap_or_default()
                        .chars()
                        .take(300)
                        .collect::<String>(),
                    item["data"]["programmatic_json"]
                        .to_string()
                        .chars()
                        .take(300)
                        .collect::<String>()
                );
            }
        }
    }
    println!("same {same} different {different} unresolved resources {unresolved}");
    println!("id type: same {same_kind} different {different_kind}");
    Ok(())
}
