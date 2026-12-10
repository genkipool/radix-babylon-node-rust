//! Measures what reading receipts back from the node's tip costs, to size a deeper scan for
//! the first sightings of key-value keys: over the same `count` receipts, (1) only reading them,
//! (2) reading and looking for any key-value store's node id in their bytes (Aho-Corasick over
//! every store the index counts), (3) reading and decoding every one. Reports time, receipts,
//! bytes and, for (2), how many receipts hold an id (only those would need decoding).
//! `receipt_scan_lab <node db dir> <secondary dir> <index dir> <count> [passes]`, passes a
//! comma-separated list of `read`, `filter`, `decode`, `writes` (decode and take out the
//! key-value, metadata and accounts' rules writes, as the seed's scan does; default
//! `read,filter,decode,read`).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::path::Path;
use std::time::Instant;

use aho_corasick::AhoCorasick;
use radixd_index_store::{Store, Table};
use radixd_state_seed::node_db::NodeDb;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (node, secondary, index, count, passes) = match args.as_slice() {
        [_, n, s, i, c] => (n, s, i, c, "read,filter,decode,read"),
        [_, n, s, i, c, p] => (n, s, i, c, p.as_str()),
        _ => {
            return Err(
                "usage: receipt_scan_lab <node db> <secondary dir> <index dir> <count> \
                 [passes]"
                    .into(),
            );
        }
    };
    let count: u64 = count.parse().map_err(|e| format!("count: {e}"))?;
    let view = NodeDb::open_secondary(Path::new(node), Path::new(secondary))
        .map_err(|e| format!("open node db: {e}"))?;
    let tip = view.tip().map_err(|e| format!("{e:?}"))?.ok_or("no tip")?;
    let store = Store::open(Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let ids: Vec<Vec<u8>> = store
        .scan_prefix(Table::KvCount, &[])
        .map_err(|e| format!("{e:?}"))?
        .into_iter()
        .filter_map(|(k, _)| k.get(..30).map(<[u8]>::to_vec))
        .collect();
    let started = Instant::now();
    let finder = AhoCorasick::new(&ids).map_err(|e| format!("{e}"))?;
    println!(
        "tip {tip}, {} store ids, automaton built in {:?}",
        ids.len(),
        started.elapsed()
    );
    // The first pass also fills the page cache: the default reads again last to see that.
    for mode in passes.split(',') {
        let started = Instant::now();
        let (mut read, mut bytes, mut hits, mut failed) = (0u64, 0u64, 0u64, 0u64);
        let mut lowest = tip;
        view.receipts_back(tip + 1, |version, value| {
            lowest = version;
            read += 1;
            bytes += value.len() as u64;
            match mode {
                "filter" => hits += u64::from(finder.is_match(value)),
                "writes" => {
                    if let Ok(r) = radixd_ledger_types::decode_receipt(value) {
                        hits += radixd_ingest::kv_writes(&r).map_or(0, |w| w.len() as u64);
                        hits += radixd_ingest::metadata_writes(&r).map_or(0, |w| w.len() as u64);
                        hits +=
                            radixd_ingest::account_rule_writes(&r).map_or(0, |w| w.len() as u64);
                    } else {
                        failed += 1;
                    }
                }
                "decode" => {
                    failed += u64::from(radixd_ledger_types::decode_receipt(value).is_err())
                }
                _ => {}
            }
            Ok(read >= count)
        })
        .map_err(|e| format!("{e:?}"))?;
        println!(
            "{mode:<6} {read} receipts down to {lowest}, {bytes} B, {:?}, hits {hits}, \
             decode failures {failed}",
            started.elapsed()
        );
    }
    Ok(())
}
