//! Counts what a node's state holds in key-value stores: stores, entries per partition, and the
//! bytes of their keys and values. `kv_count <node db> <secondary dir>`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::collections::BTreeMap;
use std::path::Path;

use radix_common::prelude::EntityType;
use radixd_state_seed::node_db::{NodeDb, SUBSTATES};

/// `SpreadPrefixKeyMapper::HASHED_PREFIX_LENGTH` plus the key's length byte.
const ENTITY_BYTE: usize = 1 + 20;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, db, sec] = args.as_slice() else {
        return Err("usage: kv_count <node db> <secondary dir>".into());
    };
    let view = NodeDb::open_secondary(Path::new(db), Path::new(sec)).map_err(|e| e.to_string())?;
    let mut partitions: BTreeMap<u8, (u64, u64, u64)> = BTreeMap::new();
    let mut stores = 0u64;
    let mut last: Vec<u8> = Vec::new();
    view.for_each(SUBSTATES, |key, value| {
        if key.get(ENTITY_BYTE).and_then(|b| EntityType::from_repr(*b))
            != Some(EntityType::InternalKeyValueStore)
        {
            return Ok(());
        }
        let node = key.get(..ENTITY_BYTE + 30).unwrap_or_default();
        if node != last.as_slice() {
            stores += 1;
            last = node.to_vec();
        }
        let partition = key.get(ENTITY_BYTE + 30).copied().unwrap_or(255);
        let entry = partitions.entry(partition).or_default();
        entry.0 += 1;
        entry.1 += key.len() as u64;
        entry.2 += value.len() as u64;
        Ok(())
    })
    .map_err(|e| format!("{e:?}"))?;
    println!("stores {stores}");
    for (partition, (count, key_bytes, value_bytes)) in partitions {
        println!(
            "partition {partition}: {count} substates, keys {key_bytes} B, values {value_bytes} B"
        );
    }
    Ok(())
}
