//! Dumps the metadata definition order an index holds, to test ordering rules against the
//! Gateway: one line per key, in the stored order (newest first, as the Gateway pages),
//! tab-separated `address, name, first seen, stored place, known/unknown`, where `unknown`
//! marks a key whose first sighting was not found (dated by its last write).
//! `meta_order_lab <index> <stokenet|mainnet> [address...]` (all entities with an unknown key
//! when none given; opens the index: stop anything else using it).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::collections::BTreeSet;

use radixd_index_store::{PLACE_UNKNOWN, Rows as _, Table, decode_first_seen};

#[path = "common/index.rs"]
mod index;
#[path = "common/key_order.rs"]
mod key_order;

/// A metadata key's name: the key is the name's SBOR string (`5c` when present, `0c`, LEB128
/// length, UTF-8).
fn name(key: &[u8]) -> String {
    let body = key.strip_prefix(&[0x5c]).unwrap_or(key);
    let body = body.strip_prefix(&[0x0c]).unwrap_or(body);
    let mut at = 0;
    while body.get(at).is_some_and(|b| b & 0x80 != 0) {
        at += 1;
    }
    String::from_utf8_lossy(body.get(at + 1..).unwrap_or_default()).into_owned()
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(index), Some(network)) = (args.get(1), args.get(2)) else {
        return Err("usage: meta_order_lab <index> <stokenet|mainnet> [address...]".into());
    };
    let (store, enc, dec) = index::open(index, network)?;
    let entities: BTreeSet<Vec<u8>> = if args.len() > 3 {
        args[3..]
            .iter()
            .map(|a| dec.validate_and_decode(a).map(|(_, b)| b))
            .collect::<Result<_, _>>()
            .map_err(|e| format!("{e:?}"))?
    } else {
        store
            .scan_prefix(Table::MetadataKey, &[])
            .map_err(|e| format!("{e:?}"))?
            .into_iter()
            .filter(|(_, v)| decode_first_seen(v).is_some_and(|(_, p)| p == PLACE_UNKNOWN))
            .filter_map(|(k, _)| k.get(..30).map(<[u8]>::to_vec))
            .collect()
    };
    for entity in entities {
        let address = enc.encode(&entity).map_err(|e| format!("{e:?}"))?;
        for k in key_order::key_order(
            &store,
            (Table::MetadataKeyOrder, Table::MetadataKey),
            &entity,
        )? {
            let (key, first, place, known) = (name(&k.key), k.first_seen, k.place, k.known);
            println!("{address}\t{key}\t{first}\t{place}\t{known}");
        }
    }
    Ok(())
}
