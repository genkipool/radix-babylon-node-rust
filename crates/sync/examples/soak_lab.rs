//! Soak test, the node's shape: `soak_lab <core api url> <stokenet|mainnet> <index dir>
//! <port> <hours>` follows the tip into the index and serves the API from the same index in the
//! same process (behind the guarded listener, refusing reads past 30 s behind), for `hours`.
//!
//! Every minute it prints a tab-separated line: UTC time, index version, how far the index's
//! round is behind the clock (s), versions indexed that minute, RSS and peak RSS (MiB), index
//! size on disk (MiB), sync errors so far, and the index's memtables (MiB). A sync error is
//! logged and retried after 5 s: the test is how it holds up, not how it stops.

#![allow(clippy::print_stdout, clippy::print_stderr, reason = "a lab tool")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use radix_common::network::NetworkDefinition;
use radixd_api_compat::guard::{GuardedListener, LIMITS};
use radixd_api_compat::http::{ApiState, MAX_LAG, router, system_now_ms};
use radixd_index_store::Store;

fn status_kib(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn serve(store: Arc<Store>, network: NetworkDefinition, port: u16) {
    let state = Arc::new(ApiState {
        store,
        network,
        max_lag: Some(MAX_LAG),
        now_ms: system_now_ms,
    });
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        eprintln!("the API runtime does not start");
        return;
    };
    runtime.block_on(async move {
        match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => {
                let guarded = GuardedListener::new(listener, LIMITS);
                if let Err(e) = axum::serve(guarded, router(state)).await {
                    eprintln!("the API stopped: {e}");
                }
            }
            Err(e) => eprintln!("port {port}: {e}"),
        }
    });
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, core_api, network, dir, port, hours] = args.as_slice() else {
        return Err(
            "usage: soak_lab <core api url> <stokenet|mainnet> <index dir> <port> <hours>".into(),
        );
    };
    let definition = match network.as_str() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => return Err(format!("unknown network {other}")),
    };
    let port: u16 = port.parse().map_err(|_| "port must be a number")?;
    let hours: f64 = hours.parse().map_err(|_| "hours must be a number")?;
    let dir = PathBuf::from(dir);
    let store = Arc::new(Store::open(&dir, false).map_err(|e| format!("{e:?}"))?);
    let api_store = Arc::clone(&store);
    std::thread::spawn(move || serve(api_store, definition, port));

    let mut pipeline = radixd_indexer::Pipeline::resume(Arc::clone(&store), 1 << 20)
        .map_err(|e| format!("{e:?}"))?;
    let source = radixd_sync::Source {
        core_api: core_api.clone(),
        network: network.clone(),
        limit: 1000,
        max_page_bytes: 2 << 30,
        ahead: 4,
        attempts: 5,
    };
    let end = Instant::now() + Duration::from_secs_f64(hours * 3600.0);
    let mut next_line = Instant::now();
    let mut errors = 0u64;
    let mut version_at_line = pipeline.wanted_from().saturating_sub(1);
    println!(
        "utc\tversion\tbehind_s\tversions_min\trss_mib\tpeak_mib\tindex_mib\terrors\tmemtable_mib"
    );
    while Instant::now() < end {
        match radixd_sync::follow_stream(&mut pipeline, &source, u64::MAX, |_| {}) {
            Ok(_) => std::thread::sleep(Duration::from_secs(1)),
            Err(e) => {
                errors += 1;
                eprintln!("{} sync error {errors}: {e:?}", utc_now());
                std::thread::sleep(Duration::from_secs(5));
                // Start again from what was committed.
                pipeline = radixd_indexer::Pipeline::resume(Arc::clone(&store), 1 << 20)
                    .map_err(|e| format!("{e:?}"))?;
            }
        }
        if Instant::now() >= next_line {
            next_line += Duration::from_secs(60);
            let version = pipeline.wanted_from().saturating_sub(1);
            let behind_s = radixd_api_compat::ledger::tip_round_ms(&store)
                .ok()
                .flatten()
                .map_or(-1, |ms| (system_now_ms() - ms) / 1000);
            println!(
                "{}\t{version}\t{behind_s}\t{}\t{}\t{}\t{}\t{errors}\t{}",
                utc_now(),
                version.saturating_sub(version_at_line),
                status_kib("VmRSS:") / 1024,
                status_kib("VmHWM:") / 1024,
                dir_bytes(&dir) >> 20,
                store.memtable_bytes().unwrap_or(0) >> 20
            );
            version_at_line = version;
        }
    }
    Ok(())
}
