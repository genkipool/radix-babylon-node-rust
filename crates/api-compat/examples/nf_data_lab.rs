//! Checks the programmatic JSON of recorded `state/non-fungible/data` answers: each resource's
//! data schema is resolved from a node's database (its `TypeInfo`, then its own schema
//! partition or a package blueprint's), each recorded `raw_hex` converted, and the result
//! compared with the Gateway's `programmatic_json`.
//! `nf_data_lab <node db> <secondary dir> <recordings.jsonl> <stokenet|mainnet>`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use radix_common::prelude::*;
use radixd_api_compat::sbor_json::programmatic_json;
use radixd_ingest::{data_type, id_type};
use radixd_state_seed::node_db::NodeDb;

#[path = "common/node_schema.rs"]
mod node_schema;
use node_schema::{Resolved, node_named, open, resolve, responses};

/// The resource's data schema and type, or why not.
fn data_schema(view: &NodeDb, resource: &NodeId) -> Result<Resolved, String> {
    let type_info = view
        .substate(resource, 0, &[0])
        .map_err(|e| format!("{e:?}"))?
        .ok_or("no TypeInfo")?;
    resolve(view, resource, data_type(&type_info).ok_or("no data type")?)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, db, sec, recordings, network] = args.as_slice() else {
        return Err(
            "usage: nf_data_lab <node db> <secondary dir> <recordings.jsonl> <network>".into(),
        );
    };
    let (view, encoder, decoder) = open(db, sec, network)?;
    let (mut same, mut different, mut unresolved) = (0u32, 0u32, 0u32);
    let (mut same_kind, mut different_kind) = (0u32, 0u32);
    for answer in responses(recordings)? {
        let answer = answer?;
        let Some(address) = answer["resource_address"].as_str() else {
            continue;
        };
        let resource = node_named(&decoder, address)?;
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
        let (schema, type_id) = match data_schema(&view, &resource) {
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
                    ours.map(|v| v.to_string()).unwrap_or_default(),
                    item["data"]["programmatic_json"]
                );
            }
        }
    }
    println!("same {same} different {different} unresolved resources {unresolved}");
    println!("id type: same {same_kind} different {different_kind}");
    Ok(())
}
