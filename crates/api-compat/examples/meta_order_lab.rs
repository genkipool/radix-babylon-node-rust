//! Dumps the metadata definition order an index holds, to test ordering rules against the
//! Gateway: one line per key, in the stored order (newest first, as the Gateway pages),
//! tab-separated `address, name, first seen, stored place, known/unknown`, where `unknown`
//! marks a key whose first sighting was not found (dated by its last write).
//! `meta_order_lab <index> <stokenet|mainnet> [address...]` (all entities with an unknown key
//! when none given; opens the index: stop anything else using it).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::collections::BTreeSet;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::network::NetworkDefinition;
use radixd_index_store::{
    PLACE_UNKNOWN, Store, Table, decode_first_seen, decode_first_seen_order_key,
};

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
    let network = match network.as_str() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => return Err(format!("unknown network {other}")),
    };
    let enc = AddressBech32Encoder::new(&network);
    let dec = AddressBech32Decoder::new(&network);
    let store = Store::open(std::path::Path::new(index), false).map_err(|e| format!("{e:?}"))?;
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
        let rows = store
            .scan_prefix_rev(Table::MetadataKeyOrder, &entity, None, usize::MAX)
            .map_err(|e| format!("{e:?}"))?;
        for (row, _) in rows {
            let (_, first, place, key) =
                decode_first_seen_order_key(&row).ok_or("a malformed order row")?;
            let stored = store
                .lookup(Table::MetadataKey, &[&entity[..], key].concat())
                .map_err(|e| format!("{e:?}"))?
                .and_then(|v| decode_first_seen(&v));
            let known = match stored {
                Some((_, p)) if p != PLACE_UNKNOWN => "known",
                _ => "unknown",
            };
            println!("{address}\t{}\t{first}\t{place}\t{known}", name(key));
        }
    }
    Ok(())
}
