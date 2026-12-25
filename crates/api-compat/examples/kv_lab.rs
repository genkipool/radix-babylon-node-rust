//! Checks the programmatic JSON of recorded `state/key-value-store/{keys,data}` answers: each
//! store's key and value types are resolved from a node's database (its `TypeInfo`, then the
//! store's own schema partition or a package blueprint's), each recorded `raw_hex` converted,
//! and the result compared with the Gateway's `programmatic_json`.
//! `kv_lab <node db> <secondary dir> <stokenet|mainnet> <recordings.jsonl>...`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use radix_common::prelude::*;
use radixd_api_compat::sbor_json::programmatic_json;
use radixd_ingest::kv_types;

#[path = "common/node_schema.rs"]
mod node_schema;
use node_schema::{node_named, open, resolve, responses};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, db, sec, network, recordings @ ..] = args.as_slice() else {
        return Err(
            "usage: kv_lab <node db> <secondary dir> <network> <recordings.jsonl>...".into(),
        );
    };
    let (view, encoder, decoder) = open(db, sec, network)?;
    let (mut same, mut different, mut unresolved) = (0u32, 0u32, 0u32);
    for recording in recordings {
        for answer in responses(recording)? {
            let answer = answer?;
            let Some(address) = answer["key_value_store_address"].as_str() else {
                continue;
            };
            let store = node_named(&decoder, address)?;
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
