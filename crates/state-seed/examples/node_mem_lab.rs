//! Opens a node's database as a secondary and reports what that alone costs: the time, the
//! RSS, and RocksDB's memory for the open files' readers and the memtables, per family.
//! `node_mem_lab <node db dir> <secondary dir> [index cache MiB]`; with a cache size the
//! index and filter blocks go into a block cache of that size, then a sample of receipts is
//! read to show what the cache costs in time.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::path::Path;
use std::time::Instant;

use radixd_state_seed::node_db::NodeDb;

fn status_kib(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (node, secondary, cache) = match args.as_slice() {
        [_, node, secondary] => (node, secondary, None),
        [_, node, secondary, mib] => (
            node,
            secondary,
            Some(
                mib.parse::<usize>()
                    .map_err(|e| format!("cache MiB: {e}"))?
                    << 20,
            ),
        ),
        _ => return Err("usage: node_mem_lab <node db dir> <secondary dir> [cache MiB]".into()),
    };
    let before = status_kib("VmRSS:");
    let started = Instant::now();
    let view = NodeDb::open_secondary_with(Path::new(node), Path::new(secondary), cache)
        .map_err(|e| format!("open node db: {e}"))?;
    println!(
        "opened in {:?}; RSS {} -> {} MiB",
        started.elapsed(),
        before / 1024,
        status_kib("VmRSS:") / 1024
    );
    let (mut readers, mut memtables) = (0u64, 0u64);
    for (family, r, m) in view.reader_memory() {
        readers += r;
        memtables += m;
        println!(
            "{family:<34} readers {:>8} MiB memtables {:>6} MiB",
            r >> 20,
            m >> 20
        );
    }
    println!(
        "total readers {} MiB, memtables {} MiB",
        readers >> 20,
        memtables >> 20
    );
    // A spread of receipts, as the seed reads them (point reads across the whole history).
    let tip = view.tip().map_err(|e| format!("{e:?}"))?.unwrap_or(0);
    let mut versions: Vec<u64> = (0..20_000u64)
        .map(|i| 1 + (i.wrapping_mul(2_654_435_761) % tip.max(1)))
        .collect();
    if std::env::var_os("SORTED").is_some() {
        // In version order, as the seed reads them.
        versions.sort_unstable();
    }
    let started = Instant::now();
    let mut found = 0u32;
    for version in versions {
        if view
            .receipt_and_identifiers(version)
            .map_err(|e| format!("{e:?}"))?
            .is_some()
        {
            found += 1;
        }
    }
    println!(
        "20000 receipt reads ({found} found) in {:?}; RSS {} MiB, peak {} MiB",
        started.elapsed(),
        status_kib("VmRSS:") / 1024,
        status_kib("VmHWM:") / 1024
    );
    Ok(())
}
