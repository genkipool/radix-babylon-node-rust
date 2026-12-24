//! Measures a sync: `sync_lab <core api url> <network> <index dir> <until version>
//! [round window | all]`; prints
//! progress every 50 pages and, at the end, speed, the network's share and peak RSS.

use std::sync::Arc;
use std::time::Instant;

fn peak_rss_mib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .map_or(0, |kib: u64| kib / 1024)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (core_api, network, dir, until, window) = match args.as_slice() {
        [_, c, n, d, u] => (c, n, d, u, Some(radixd_indexer::DEFAULT_ROUND_WINDOW)),
        [_, c, n, d, u, w] if w == "all" => (c, n, d, u, None),
        [_, c, n, d, u, w] => (
            c,
            n,
            d,
            u,
            Some(
                w.parse()
                    .map_err(|_| "the round window must be versions or all")?,
            ),
        ),
        _ => {
            return Err(
                "usage: sync_lab <core api url> <network> <index dir> <until version> \
                 [round window | all]"
                    .into(),
            );
        }
    };
    let until: u64 = until.parse().map_err(|_| "until must be a version")?;
    let store = Arc::new(
        radixd_index_store::Store::open(std::path::Path::new(dir), false)
            .map_err(|e| format!("{e:?}"))?,
    );
    let store_for_sizes = store.clone();
    let mut pipeline = radixd_indexer::Pipeline::resume(store, 1 << 20)
        .map_err(|e| format!("{e:?}"))?
        .with_round_window(window);
    let source = radixd_sync::Source {
        core_api: core_api.clone(),
        network: network.clone(),
        limit: 1000,
        max_page_bytes: radixd_ledger_source::MAX_PAGE_BYTES,
        ahead: 4,
        system_api: None,
        attempts: 5,
    };
    let from = pipeline.wanted_from();
    let started = Instant::now();
    let done = radixd_sync::follow_stream(&mut pipeline, &source, until, |p| {
        if p.pages % 50 == 0 {
            eprintln!(
                "v{} pages {} written {} rss_peak {} MiB",
                p.last_version,
                p.pages,
                p.written,
                peak_rss_mib()
            );
        }
    })
    .map_err(|e| format!("{e:?}"))?;
    let secs = started.elapsed().as_secs_f64();
    eprintln!(
        "from {from} to {}: {} verified, {} written in {secs:.1} s ({:.0}/s); waiting for the network {:.1} s, working {:.1} s; peak RSS {} MiB; links in memory {:?}",
        done.last_version,
        done.verified,
        done.written,
        done.verified as f64 / secs,
        done.waiting.as_secs_f64(),
        done.working.as_secs_f64(),
        peak_rss_mib(),
        pipeline.links_in_memory()
    );
    for table in radixd_index_store::Table::ALL {
        let (keys, sst, mem) = store_for_sizes
            .table_size(table)
            .map_err(|e| format!("{e:?}"))?;
        eprintln!(
            "table {:<15} ~{keys:>12} keys  {:>9.1} MiB on disk  {:>7.1} MiB in memtables",
            table.cf_name(),
            sst as f64 / 1048576.0,
            mem as f64 / 1048576.0
        );
    }
    Ok(())
}
