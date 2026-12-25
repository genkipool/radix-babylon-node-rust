//! Dumps the key order an index holds for key-value stores, to test ordering rules against the
//! Gateway: one line per key, in the stored order (newest first, as the Gateway pages),
//! tab-separated `address, key hex, first seen, stored place, storage-hash place,
//! known/unknown`, where `unknown` marks a key whose first sighting was not found.
//! `kv_order_lab <index> <stokenet|mainnet> <address...>` (opens the index: stop anything else
//! using it).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use radixd_index_store::{PLACE_UNKNOWN, Table};
use radixd_ingest::storage_order_place;

#[path = "common/index.rs"]
mod index;
#[path = "common/key_order.rs"]
mod key_order;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(index), Some(network)) = (args.get(1), args.get(2)) else {
        return Err("usage: kv_order_lab <index> <stokenet|mainnet> <address...>".into());
    };
    let (store, enc, dec) = index::open(index, network)?;
    for address in args.iter().skip(3) {
        let (_, entity) = dec
            .validate_and_decode(address)
            .map_err(|e| format!("{e:?}"))?;
        let address = enc.encode(&entity).map_err(|e| format!("{e:?}"))?;
        for k in key_order::key_order(&store, (Table::KvKeyOrder, Table::KvKey), &entity)? {
            let hashed = storage_order_place(PLACE_UNKNOWN, PLACE_UNKNOWN, &k.key);
            let (key, first, place, known) = (hex(&k.key), k.first_seen, k.place, k.known);
            println!("{address}\t{key}\t{first}\t{place}\t{hashed}\t{known}");
        }
    }
    Ok(())
}
