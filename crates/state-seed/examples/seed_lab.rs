//! Seeds an index from a running node's database and reports the time, the rows, the peak RSS
//! and the size per table.
//! `seed_lab <node db dir> <secondary dir> <index dir> [epoch search [rewrite scan]]`;
//! `SEED_INDEX_CACHE_MIB` puts the node files' index blocks in a cache of that size;
//! `SEED_SCAN_THREADS` decodes them in that many threads (default 0: as many as the machine
//! has, at most 8).
//! `SEED_FIRST_SIGHTING_SCAN` reads at most that many receipts back (default: all) for
//! key-value entries', metadata's and accounts' rules' first sightings.
//! `SEED_PENDING_BUDGET` gives the bytes of pending entries each check step keeps in memory
//! (default `DEFAULT_PENDING_BUDGET`; 0 keeps them all on disk).
//! `SEED_MARKERS` marks the transactions of that many versions (default: as `radixd` does;
//! `all`: every one the node keeps).
//! `SEED_LINGER_SECS` then drops the node's view, as `radixd run` does after a seed, and prints
//! the process's anonymous and file-backed RSS once a minute for that long (memory kept after
//! a seed).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::path::Path;
use std::time::Instant;

use radixd_index_store::{Store, Table};
use radixd_state_seed::node_db::NodeDb;
use radixd_state_seed::{
    DEFAULT_FIRST_SIGHTING_SCAN, DEFAULT_PENDING_BUDGET, DEFAULT_REWRITE_SCAN, SeedLimits,
    seed_with_limits,
};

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

fn peak_rss_kib() -> u64 {
    status_kib("VmHWM:")
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let number = |what: &str, v: &String| v.parse::<u64>().map_err(|e| format!("{what}: {e}"));
    let (node, secondary, index, search, scan) = match args.as_slice() {
        [_, n, s, i] => (n, s, i, 100_000, DEFAULT_REWRITE_SCAN),
        [_, n, s, i, e] => (n, s, i, number("epoch search", e)?, DEFAULT_REWRITE_SCAN),
        [_, n, s, i, e, r] => (
            n,
            s,
            i,
            number("epoch search", e)?,
            number("rewrite scan", r)?,
        ),
        _ => {
            return Err("usage: seed_lab <node db> <secondary dir> <index dir> \
                 [epoch search [rewrite scan]]"
                .into());
        }
    };
    let started = Instant::now();
    // `SEED_INDEX_CACHE_MIB`: put the node files' index blocks in a cache of that size.
    let cache = std::env::var("SEED_INDEX_CACHE_MIB")
        .ok()
        .map(|mib| mib.parse::<usize>().map(|m| m << 20))
        .transpose()
        .map_err(|e| format!("SEED_INDEX_CACHE_MIB: {e}"))?;
    let view = NodeDb::open_secondary_with(Path::new(node), Path::new(secondary), cache)
        .map_err(|e| format!("open node db: {e}"))?;
    let opened = started.elapsed();
    let store = Store::open(Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let first_sighting = std::env::var("SEED_FIRST_SIGHTING_SCAN")
        .ok()
        .map(|n| n.parse::<u64>())
        .transpose()
        .map_err(|e| format!("SEED_FIRST_SIGHTING_SCAN: {e}"))?
        .unwrap_or(DEFAULT_FIRST_SIGHTING_SCAN);
    let threads = std::env::var("SEED_SCAN_THREADS")
        .ok()
        .map(|n| n.parse::<usize>())
        .transpose()
        .map_err(|e| format!("SEED_SCAN_THREADS: {e}"))?
        .unwrap_or(0);
    let pending_budget = std::env::var("SEED_PENDING_BUDGET")
        .ok()
        .map(|n| n.parse::<usize>())
        .transpose()
        .map_err(|e| format!("SEED_PENDING_BUDGET: {e}"))?
        .unwrap_or(DEFAULT_PENDING_BUDGET);
    let markers = match std::env::var("SEED_MARKERS").ok().as_deref() {
        None => SeedLimits::default().markers,
        Some("all") => None,
        Some(n) => Some(n.parse().map_err(|e| format!("SEED_MARKERS: {e}"))?),
    };
    let limits = SeedLimits {
        rewrite: scan,
        first_sighting,
        threads,
        pending_budget,
        markers,
    };
    let report = seed_with_limits(&view, &store, search, limits).map_err(|e| format!("{e:?}"))?;
    let total = started.elapsed();
    println!("opened secondary in {opened:?}");
    println!("{report:#?}");
    println!("total {total:?}, peak RSS {} MiB", peak_rss_kib() / 1024);
    for (family, readers, memtables) in view.reader_memory() {
        println!("node {family:<34} readers {readers:>12} B memtables {memtables:>10} B");
    }
    for table in Table::ALL {
        let (keys, sst, mem) = store.table_size(table).map_err(|e| format!("{e:?}"))?;
        println!(
            "{:<15} keys~{keys:>10} sst {sst:>12} B mem {mem:>10} B",
            table.cf_name()
        );
    }
    let linger = std::env::var("SEED_LINGER_SECS")
        .ok()
        .map(|n| n.parse::<u64>())
        .transpose()
        .map_err(|e| format!("SEED_LINGER_SECS: {e}"))?
        .unwrap_or(0);
    if linger > 0 {
        drop(view);
        let since = Instant::now();
        loop {
            println!(
                "linger {:>5} s RssAnon {} MiB RssFile {} MiB",
                since.elapsed().as_secs(),
                status_kib("RssAnon:") / 1024,
                status_kib("RssFile:") / 1024
            );
            if since.elapsed().as_secs() >= linger {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }
    Ok(())
}
