//! Prints what a node's database holds for one node id (hex): its ancestry record and its
//! substate keys. `node_peek <node db> <secondary dir> <node id hex>`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::path::Path;

use radix_common::crypto::hash;
use radixd_state_seed::node_db::{ANCESTRY, NodeDb, SUBSTATES};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, db, sec, id] = args.as_slice() else {
        return Err("usage: node_peek <node db> <secondary dir> <node id hex>".into());
    };
    let node = hex::decode(id).map_err(|e| e.to_string())?;
    let view = NodeDb::open_secondary(Path::new(db), Path::new(sec)).map_err(|e| e.to_string())?;
    println!("tip {:?}", view.tip().map_err(|e| format!("{e:?}"))?);
    let prefix = [&[50u8][..], &hash(&node).0[..20], &node].concat();
    view.for_each(ANCESTRY, |k, v| {
        if k == node.as_slice() {
            println!("ancestry {}", hex::encode(v));
        }
        Ok(())
    })
    .map_err(|e| format!("{e:?}"))?;
    view.for_each(SUBSTATES, |k, v| {
        if k.starts_with(&prefix) {
            println!(
                "substate partition {} sort {} value {}",
                k[prefix.len()],
                hex::encode(&k[prefix.len() + 1..]),
                hex::encode(v)
            );
        }
        Ok(())
    })
    .map_err(|e| format!("{e:?}"))
}
