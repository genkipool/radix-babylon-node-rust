//! Dumps the key order an index holds for key-value stores, to test ordering rules against the
//! Gateway: one line per key, in the stored order (newest first, as the Gateway pages),
//! tab-separated `address, key hex, first seen, stored place, storage-hash place,
//! known/unknown`, where `unknown` marks a key whose first sighting was not found.
//! `kv_order_lab <index> <stokenet|mainnet> <address...>` (opens the index: stop anything else
//! using it).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::network::NetworkDefinition;
use radixd_index_store::{
    MINT_PLACE_UNKNOWN, Store, Table, decode_nf_mint, decode_nf_mint_order_key,
};
use radixd_ingest::storage_order_place;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(index), Some(network)) = (args.get(1), args.get(2)) else {
        return Err("usage: kv_order_lab <index> <stokenet|mainnet> <address...>".into());
    };
    let network = match network.as_str() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => return Err(format!("unknown network {other}")),
    };
    let enc = AddressBech32Encoder::new(&network);
    let dec = AddressBech32Decoder::new(&network);
    let store = Store::open(std::path::Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    for address in args.iter().skip(3) {
        let (_, entity) = dec
            .validate_and_decode(address)
            .map_err(|e| format!("{e:?}"))?;
        let address = enc.encode(&entity).map_err(|e| format!("{e:?}"))?;
        let rows = store
            .scan_prefix_rev(Table::KvKeyOrder, &entity, None, usize::MAX)
            .map_err(|e| format!("{e:?}"))?;
        for (row, _) in rows {
            let (_, first, place, key) =
                decode_nf_mint_order_key(&row).ok_or("a malformed order row")?;
            let stored = store
                .lookup(Table::KvKey, &[&entity[..], key].concat())
                .map_err(|e| format!("{e:?}"))?
                .and_then(|v| decode_nf_mint(&v));
            let known = match stored {
                Some((_, p)) if p != MINT_PLACE_UNKNOWN => "known",
                _ => "unknown",
            };
            let hashed = storage_order_place(MINT_PLACE_UNKNOWN, MINT_PLACE_UNKNOWN, key);
            println!(
                "{address}\t{}\t{first}\t{place}\t{hashed}\t{known}",
                hex(key)
            );
        }
    }
    Ok(())
}
